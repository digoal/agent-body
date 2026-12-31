pub mod http;
pub mod api;
pub mod audit_api;
pub mod oidc;
pub mod im_gateway;
pub mod topology;
pub mod locks_api;
pub mod parity_api;
pub(crate) mod policy_guard;
pub mod assets;
mod connection;
pub mod server;
pub mod sessions;
pub mod session_api;
pub mod session_insights;
pub mod session_statements;

pub use server::{WebServer, WebConfig};

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;
    use crate::storage::sqlite_provider::SqliteStorageProvider;
    use crate::storage::StorageProvider;
    use crate::storage::CoordinationLock;
    use crate::storage::CoordinationStore;
    use crate::web::http::{HttpRequest, Method, StatusCode};

    #[test]
    fn test_web_write_boundary_requires_token_origin_and_json_content_type() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite memory init"));
        storage.init().expect("sqlite init");
        let start_time = Instant::now();
        let req = HttpRequest {
            method: Method::Post,
            path: "/api/v1/links/repair".to_string(),
            raw_query: String::new(),
            query_params: Default::default(),
            headers: [("content-type".to_string(), "application/json".to_string())]
                .into_iter()
                .collect(),
            body: b"{}".to_vec(),
        };

        let denied = server::WebServer::route_request_arc_with_policy(
            &req,
            storage.clone(),
            &start_time,
            &None,
            true,
        );
        assert_eq!(denied.status, StatusCode::FORBIDDEN);

        let token = Some("web-test-token".to_string());
        let mut bad_origin = req.clone();
        bad_origin.headers.insert("origin".to_string(), "https://evil.example".to_string());
        let origin_resp = server::WebServer::route_request_arc_with_policy(
            &bad_origin,
            storage.clone(),
            &start_time,
            &token,
            true,
        );
        assert_eq!(origin_resp.status, StatusCode::FORBIDDEN);

        let mut bad_content_type = req.clone();
        bad_content_type.headers.insert("content-type".to_string(), "text/plain".to_string());
        bad_content_type.headers.insert("authorization".to_string(), "Bearer web-test-token".to_string());
        let content_type_resp = server::WebServer::route_request_arc_with_policy(
            &bad_content_type,
            storage.clone(),
            &start_time,
            &token,
            true,
        );
        assert_eq!(content_type_resp.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);

        let mut runtime_req = req.clone();
        runtime_req.path = "/api/v1/body/runtime-mode".to_string();
        runtime_req.body = br#"{"mode":"bypass"}"#.to_vec();
        runtime_req.headers.insert("authorization".to_string(), "Bearer web-test-token".to_string());
        let runtime_resp = server::WebServer::route_request_arc_with_policy(
            &runtime_req,
            storage.clone(),
            &start_time,
            &token,
            true,
        );
        assert_eq!(runtime_resp.status, StatusCode::FORBIDDEN);
        let policy_audits = crate::storage::Storage::new(storage.clone())
            .query_audit_events(&crate::storage::models::AuditQueryFilter {
                domain: Some("IN_AGENT".to_string()),
                category: Some("web_api".to_string()),
                outcome: Some("blocked".to_string()),
                limit: 20,
                ..Default::default()
            })
            .expect("query policy denial audit");
        assert!(policy_audits.iter().any(|event| {
            event.target_id.contains("/api/v1/body/runtime-mode")
                && event.before_after_delta.get("policy").and_then(|v| v.as_str()) == Some("denied")
                && event.actor_id != "anonymous"
        }));

        let mut authorized = req;
        authorized.headers.insert("authorization".to_string(), "Bearer web-test-token".to_string());
        let ok = server::WebServer::route_request_arc_with_policy(
            &authorized,
            storage,
            &start_time,
            &token,
            true,
        );
        assert_eq!(ok.status, StatusCode::OK);
    }

    #[test]
    fn test_web_same_origin_non_loopback_allowed_and_cross_origin_denied() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite memory init"));
        storage.init().expect("sqlite init");
        let start_time = Instant::now();
        let token = Some("web-test-token".to_string());

        let make_post = |host: &str, origin: &str| HttpRequest {
            method: Method::Post,
            path: "/api/v1/links/repair".to_string(),
            raw_query: String::new(),
            query_params: Default::default(),
            headers: [
                ("host".to_string(), host.to_string()),
                ("origin".to_string(), origin.to_string()),
                ("content-type".to_string(), "application/json".to_string()),
                ("authorization".to_string(), "Bearer web-test-token".to_string()),
            ]
            .into_iter()
            .collect(),
            body: b"{}".to_vec(),
        };

        // 1. 同源非回环 POST（如局域网 IP 访问 WebUI 点击实验/修复）必须放行
        let same_origin = make_post("192.168.1.50:8756", "http://192.168.1.50:8756");
        let ok = server::WebServer::route_request_arc_with_policy(
            &same_origin,
            storage.clone(),
            &start_time,
            &token,
            true,
        );
        assert_eq!(ok.status, StatusCode::OK);

        // 2. 同机不同端口必须拒绝 403 Untrusted Origin
        let diff_port = make_post("192.168.1.50:8756", "http://192.168.1.50:3000");
        let resp_port = server::WebServer::route_request_arc_with_policy(
            &diff_port,
            storage.clone(),
            &start_time,
            &token,
            true,
        );
        assert_eq!(resp_port.status, StatusCode::FORBIDDEN);
        assert!(std::str::from_utf8(&resp_port.body).unwrap().contains("Untrusted Origin"));

        // 3. 跨站恶意 Origin 必须拒绝 403
        let cross_origin = make_post("192.168.1.50:8756", "https://evil.example");
        let resp_cross = server::WebServer::route_request_arc_with_policy(
            &cross_origin,
            storage.clone(),
            &start_time,
            &token,
            true,
        );
        assert_eq!(resp_cross.status, StatusCode::FORBIDDEN);

        // 4. 畸形 userinfo 注入 Origin 必须拒绝 403
        let injected = make_post("192.168.1.50:8756", "http://evil.example@192.168.1.50:8756");
        let resp_inj = server::WebServer::route_request_arc_with_policy(
            &injected,
            storage,
            &start_time,
            &token,
            true,
        );
        assert_eq!(resp_inj.status, StatusCode::FORBIDDEN);

        // 5. 默认端口规范化匹配
        assert!(http::is_trusted_origin(
            "https://body.example.com",
            Some("body.example.com:443")
        ));
        assert!(http::is_trusted_origin(
            "http://body.example.com:80",
            Some("body.example.com")
        ));
        assert!(!http::is_trusted_origin("https://body.example.com", None));

        // 6. AUD-006: bound_port 严格校验（防御跨端口 CSRF 与 DNS rebinding）
        assert!(!http::is_allowed_host_for_server(Some("evil.rebind.test:8765"), Some(8765), false));
        assert!(http::is_allowed_host_for_server(Some("127.0.0.1:8765"), Some(8765), false));
        assert!(!http::is_trusted_origin_for_server("http://127.0.0.1:9999", Some("127.0.0.1:8765"), Some(8765), false));
        assert!(http::is_trusted_origin_for_server("http://127.0.0.1:8765", Some("127.0.0.1:8765"), Some(8765), false));
        assert!(!http::is_loopback_origin("http://127.0.0.1:badport"));
        assert!(!http::is_loopback_origin("http://localhost:99999"));
    }

    #[test]
    fn test_web_health_and_overview_routing() {
        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory init");
        storage.init().expect("sqlite init");
        let start_time = Instant::now();

        // 1. 测试 /api/v1/health
        let req_health = HttpRequest {
            method: Method::Get,
            path: "/api/v1/health".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };

        let resp_health = server::WebServer::route_request(&req_health, &storage, &start_time, &None);
        assert_eq!(resp_health.status, StatusCode::OK);
        let body_str = std::str::from_utf8(&resp_health.body).unwrap();
        assert!(body_str.contains("\"status\":\"ok\""));
        assert!(body_str.contains("\"code\":200"));

        // 2. 测试 /api/v1/overview
        let req_overview = HttpRequest {
            method: Method::Get,
            path: "/api/v1/overview".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };

        let resp_overview = server::WebServer::route_request(&req_overview, &storage, &start_time, &None);
        assert_eq!(resp_overview.status, StatusCode::OK);
        let body_overview = std::str::from_utf8(&resp_overview.body).unwrap();
        assert!(body_overview.contains("hostname"));
        assert!(body_overview.contains("cpu_cores"));

        // 3. 测试 404
        let req_404 = HttpRequest {
            method: Method::Get,
            path: "/api/v1/not_exist".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let resp_404 = server::WebServer::route_request(&req_404, &storage, &start_time, &None);
        assert_eq!(resp_404.status, StatusCode::NOT_FOUND);

        // 4. 测试 HEAD / 返回 200 且 body 为空但保留 Content-Length
        let req_head = HttpRequest {
            method: Method::Head,
            path: "/".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let resp_head = server::WebServer::route_request(&req_head, &storage, &start_time, &None);
        assert_eq!(resp_head.status, StatusCode::OK);
        assert!(resp_head.body.is_empty());
        assert!(resp_head.headers.contains_key("Content-Length"));
    }

    #[test]
    fn test_web_topology_routing() {
        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory init");
        storage.init().expect("sqlite init");
        let start_time = Instant::now();

        let req = HttpRequest {
            method: Method::Get,
            path: "/api/v1/topology".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };

        let resp = server::WebServer::route_request(&req, &storage, &start_time, &None);
        assert_eq!(resp.status, StatusCode::OK);
        let body = std::str::from_utf8(&resp.body).unwrap();
        assert!(body.contains("summary"));
        assert!(body.contains("nodes"));
        assert!(body.contains("edges"));
    }

    #[test]
    fn test_web_embedded_assets_serving() {
        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory init");
        storage.init().expect("sqlite init");
        let start_time = Instant::now();

        // 首页 HTML
        let req_index = HttpRequest {
            method: Method::Get,
            path: "/".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let resp_index = server::WebServer::route_request(&req_index, &storage, &start_time, &None);
        assert_eq!(resp_index.status, StatusCode::OK);
        assert_eq!(resp_index.headers.get("Content-Type").unwrap(), "text/html; charset=utf-8");

        // CSS
        let req_css = HttpRequest {
            method: Method::Get,
            path: "/app.css".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let resp_css = server::WebServer::route_request(&req_css, &storage, &start_time, &None);
        assert_eq!(resp_css.status, StatusCode::OK);
        assert_eq!(resp_css.headers.get("Content-Type").unwrap(), "text/css; charset=utf-8");

        // JS
        let req_js = HttpRequest {
            method: Method::Get,
            path: "/app.js".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let resp_js = server::WebServer::route_request(&req_js, &storage, &start_time, &None);
        assert_eq!(resp_js.status, StatusCode::OK);
        assert_eq!(resp_js.headers.get("Content-Type").unwrap(), "application/javascript; charset=utf-8");
    }

    #[test]
    fn test_web_locks_routing_and_release() {
        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory init");
        storage.init().expect("sqlite init");
        let start_time = Instant::now();

        // 插入测试锁
        let lock = CoordinationLock {
            lock_id: "lock-test-01".to_string(),
            resource_type: "port".to_string(),
            resource_id: "9000".to_string(),
            scope: "exclusive".to_string(),
            holder_agent: "agent_alpha".to_string(),
            holder_pid: Some(1234),
            acquired_at: chrono::Utc::now().to_rfc3339(),
            expires_at: (chrono::Utc::now() + chrono::Duration::seconds(60)).to_rfc3339(),
            metadata: None,
        };
        storage.insert_coordination_lock(&lock).expect("insert lock");

        // 1. 查询 GET /api/v1/locks
        let req_list = HttpRequest {
            method: Method::Get,
            path: "/api/v1/locks".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let resp_list = server::WebServer::route_request(&req_list, &storage, &start_time, &None);
        assert_eq!(resp_list.status, StatusCode::OK);
        let body_list = std::str::from_utf8(&resp_list.body).unwrap();
        assert!(body_list.contains("port"));
        assert!(body_list.contains("9000"));
        assert!(body_list.contains("agent_alpha"));

        // 2. 模拟 POST /api/v1/locks/release
        let release_payload = serde_json::json!({
            "resource_type": "port",
            "resource_id": "9000",
            "agent_id": "agent_alpha"
        });
        let req_release = HttpRequest {
            method: Method::Post,
            path: "/api/v1/locks/release".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: serde_json::to_vec(&release_payload).unwrap(),
        };
        let resp_release = server::WebServer::route_request(&req_release, &storage, &start_time, &None);
        assert_eq!(resp_release.status, StatusCode::OK);
        let body_release = std::str::from_utf8(&resp_release.body).unwrap();
        assert!(body_release.contains("\"released\":true"));

        // 3. 再次查询确认已释放
        let resp_after = server::WebServer::route_request(&req_list, &storage, &start_time, &None);
        let body_after = std::str::from_utf8(&resp_after.body).unwrap();
        assert!(body_after.contains("[]"));
    }

    #[test]
    fn test_web_topology_connects_fact_edges_and_process_ports() {
        use crate::storage::models::{ActiveProcessRecord, FactEdgeRecord, FactNodeRecord};

        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory init");
        storage.init().expect("sqlite init");

        // 插入真实事实节点与边
        storage.upsert_fact_node(&FactNodeRecord {
            id: "service:agent-body".to_string(),
            node_type: "service".to_string(),
            name: "agent-body".to_string(),
            label: "Agent Body Service".to_string(),
            properties: serde_json::json!({"unit": "agent-body.service"}),
            updated_at: None,
        }).expect("upsert service");

        storage.upsert_fact_node(&FactNodeRecord {
            id: "port:8756".to_string(),
            node_type: "port".to_string(),
            name: "8756".to_string(),
            label: "TCP 8756".to_string(),
            properties: serde_json::json!({"protocol": "tcp"}),
            updated_at: None,
        }).expect("upsert port");

        storage.upsert_fact_edge(&FactEdgeRecord::new_explicit(
            "service:agent-body",
            "port:8756",
            "listens_on",
            serde_json::json!({}),
            1.0,
        )).expect("upsert edge");

        // 插入带端口的活跃进程
        storage.replace_active_processes(&[ActiveProcessRecord {
            id: "proc-999".to_string(),
            pid: 999,
            name: "agent-body".to_string(),
            command: "/usr/local/bin/agent-body daemon".to_string(),
            owner: "user:digoal".to_string(),
            associated_path: Some("/root/new/work/agent-body/src/main.rs".to_string()),
            listening_ports: vec![8756],
            status: "running".to_string(),
            cpu_pct: 0.5,
            mem_bytes: 1024,
            gpu_allocated_mb: 0,
            started_at: None,
        }]).expect("replace procs");

        let graph = topology::build_full_topology(&storage);
        assert!(graph.summary.total_edges >= 3, "应包含 fact_edges + proc->port + proc->script 三条边");
        assert!(graph.summary.port_count >= 1);
        assert!(graph.summary.service_count >= 1);
        assert!(graph.summary.process_count >= 1);

        // 验证多跳爆炸半径子图查询
        let impact = topology::build_impact_topology("service:agent-body", &storage);
        assert!(impact.summary.total_nodes >= 2);
        assert!(impact.summary.total_edges >= 1);
    }

    #[test]
    fn test_web_v2_panorama_endpoints_and_locks_history() {
        use crate::storage::models::{ChangeRecord, ExternalServiceRecord, SkillCatalogRecord};

        let storage = SqliteStorageProvider::open_in_memory().expect("sqlite memory init");
        storage.init().expect("sqlite init");
        let start_time = Instant::now();

        storage.upsert_skill_catalog(&SkillCatalogRecord {
            id: "skill-1".to_string(),
            skill_name: "pgfaq".to_string(),
            root_source: "/root/new/skills".to_string(),
            skill_path: "/root/new/skills/pgfaq/SKILL.md".to_string(),
            description: "PostgreSQL core internals research".to_string(),
            triggers: vec!["postgres".to_string()],
            est_tokens: 450,
            has_scripts: false,
            has_references: false,
            status: "active".to_string(),
            last_scanned_at: None,
        }).expect("upsert skill");

        storage.upsert_external_service(&ExternalServiceRecord {
            id: "svc-1".to_string(),
            service_name: "ollama-local".to_string(),
            category: "embedding".to_string(),
            endpoint: "http://127.0.0.1:11434".to_string(),
            protocol: "http".to_string(),
            capabilities: "local embeddings".to_string(),
            auth_type: "none".to_string(),
            auth_env_var: None,
            health_endpoint: None,
            usage_example: None,
            status: "healthy".to_string(),
            last_checked_at: None,
        }).expect("upsert svc");

        storage.record_change(&ChangeRecord {
            id: None,
            change_type: "lock_acquired".to_string(),
            target: "port:8080".to_string(),
            description: Some("agent_alpha acquired port 8080".to_string()),
            details: serde_json::json!({}),
            source: "coordination".to_string(),
            source_session: None,
            created_at: None,
        }).expect("record change");

        let make_req = |path: &str| HttpRequest {
            method: Method::Get,
            path: path.to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };

        // 1. /api/v1/facts
        let r_facts = server::WebServer::route_request(&make_req("/api/v1/facts"), &storage, &start_time, &None);
        assert_eq!(r_facts.status, StatusCode::OK);
        let b_facts = std::str::from_utf8(&r_facts.body).unwrap();
        assert!(b_facts.contains("listening_ports"));
        assert!(b_facts.contains("capabilities"));

        // 2. /api/v1/ecosystem
        let r_eco = server::WebServer::route_request(&make_req("/api/v1/ecosystem"), &storage, &start_time, &None);
        assert_eq!(r_eco.status, StatusCode::OK);
        let b_eco = std::str::from_utf8(&r_eco.body).unwrap();
        assert!(b_eco.contains("pgfaq"));
        assert!(b_eco.contains("ollama-local"));

        // 3. /api/v1/ecosystem/route
        let mut req_route = make_req("/api/v1/ecosystem/route");
        req_route.query_params.insert("intent".to_string(), "postgres".to_string());
        req_route.query_params.insert("budget".to_string(), "600".to_string());
        let r_route = server::WebServer::route_request(&req_route, &storage, &start_time, &None);
        assert_eq!(r_route.status, StatusCode::OK);
        let b_route = std::str::from_utf8(&r_route.body).unwrap();
        assert!(b_route.contains("pgfaq"));
        assert!(b_route.contains("route_tokens_used"));

        // 4. /api/v1/governance
        let r_gov = server::WebServer::route_request(&make_req("/api/v1/governance"), &storage, &start_time, &None);
        assert_eq!(r_gov.status, StatusCode::OK);
        let b_gov = std::str::from_utf8(&r_gov.body).unwrap();
        assert!(b_gov.contains("placement_rules"));
        assert!(b_gov.contains("preflight"));

        // 5. /api/v1/mesh/status
        let r_mesh = server::WebServer::route_request(&make_req("/api/v1/mesh/status"), &storage, &start_time, &None);
        assert_eq!(r_mesh.status, StatusCode::OK);
        let b_mesh = std::str::from_utf8(&r_mesh.body).unwrap();
        assert!(b_mesh.contains("local_facts"));

        // 6. /api/v1/locks/history
        let r_hist = server::WebServer::route_request(&make_req("/api/v1/locks/history"), &storage, &start_time, &None);
        assert_eq!(r_hist.status, StatusCode::OK);
        let b_hist = std::str::from_utf8(&r_hist.body).unwrap();
        assert!(b_hist.contains("lock_acquired"));
    }

    #[test]
    fn test_web_parity_matrix_100_percent() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite memory init"));
        storage.init().expect("sqlite init");
        let start_time = Instant::now();

        let req = HttpRequest {
            method: Method::Get,
            path: "/api/v1/parity/matrix".to_string(),
            raw_query: "".to_string(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let resp = server::WebServer::route_request_arc(&req, storage, &start_time, &None);
        assert_eq!(resp.status, StatusCode::OK);
        let json: serde_json::Value = serde_json::from_slice(&resp.body).unwrap();
        let data = &json["data"];
        assert_eq!(data["total_mcp_tools"].as_u64(), Some(47));
        assert_eq!(data["synced_count"].as_u64(), Some(47));
        assert_eq!(data["missing_count"].as_u64(), Some(0));
        assert_eq!(data["coverage_pct"].as_f64(), Some(100.0));

        // 交叉契约守卫：47 个工具的 CLI 前缀、Web 精确路由（禁通配符 *）与 server.rs 注册路由 100% 对齐
        let server_src = include_str!("server.rs");
        let items = data["items"].as_array().expect("items array");
        assert_eq!(items.len(), 47);
        for item in items {
            let tool = item["mcp_tool"].as_str().unwrap_or("");
            let cli_cmd = item["cli_command"].as_str().unwrap_or("");
            let web_ep = item["web_endpoint"].as_str().unwrap_or("");
            assert!(
                cli_cmd.starts_with("agent-body "),
                "tool `{}` CLI 映射缺失前缀: `{}`",
                tool,
                cli_cmd
            );
            assert!(
                !web_ep.contains('*'),
                "tool `{}` Web 映射严禁通配符 `*`: `{}`",
                tool,
                web_ep
            );
            let route_path = web_ep
                .split_whitespace()
                .find(|s| s.starts_with("/api/v1/"))
                .unwrap_or("");
            assert!(
                !route_path.is_empty(),
                "tool `{}` 缺少 /api/v1/ 路由: `{}`",
                tool,
                web_ep
            );
            let quoted = format!("\"{}\"", route_path);
            assert!(
                server_src.contains(&quoted),
                "tool `{}` 路由 `{}` 未在 src/web/server.rs 注册",
                tool,
                route_path
            );
        }
    }

    #[test]
    fn test_web_parity_endpoints_roundtrip() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite memory init"));
        storage.init().expect("sqlite init");
        let start_time = Instant::now();

        let get_req = |path: &str, params: &[(&str, &str)]| -> HttpRequest {
            let mut qp = std::collections::HashMap::new();
            for (k, v) in params {
                qp.insert((*k).to_string(), (*v).to_string());
            }
            HttpRequest {
                method: Method::Get,
                path: path.to_string(),
                raw_query: "".to_string(),
                query_params: qp,
                headers: Default::default(),
                body: Vec::new(),
            }
        };
        let post_req = |path: &str, body: serde_json::Value| -> HttpRequest {
            HttpRequest {
                method: Method::Post,
                path: path.to_string(),
                raw_query: "".to_string(),
                query_params: Default::default(),
                headers: [("content-type".to_string(), "application/json".to_string())]
                    .into_iter()
                    .collect(),
                body: serde_json::to_vec(&body).unwrap(),
            }
        };

        // 1. Brief & Placement
        let r_brief = server::WebServer::route_request_arc(&get_req("/api/v1/brief", &[("intent", "postgres")]), storage.clone(), &start_time, &None);
        assert_eq!(r_brief.status, StatusCode::OK);
        let brief_body = std::str::from_utf8(&r_brief.body).unwrap();
        assert!(brief_body.contains("quality"));
        assert!(!brief_body.contains("\"agent-body.recall_receipt.v1\""));
        let r_brief_rc = server::WebServer::route_request_arc(&get_req("/api/v1/brief", &[("intent", "postgres"), ("include_receipt", "true")]), storage.clone(), &start_time, &None);
        assert_eq!(r_brief_rc.status, StatusCode::OK);
        let brief_rc_body = std::str::from_utf8(&r_brief_rc.body).unwrap();
        assert!(brief_rc_body.contains("\"receipt\""));
        assert!(brief_rc_body.contains("\"agent-body.recall_receipt.v1\""));

        let r_place = server::WebServer::route_request_arc(
            &post_req("/api/v1/placement/suggest", serde_json::json!({"object_type": "script", "name": "demo_crawler", "intent": "抓取数据"})),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_place.status, StatusCode::OK);
        assert!(std::str::from_utf8(&r_place.body).unwrap().contains("suggested_path"));

        // 2. Assets register & search
        let r_reg = server::WebServer::route_request_arc(
            &post_req("/api/v1/assets/register", serde_json::json!({"path": "/root/new/shared_proj/demo_tool.py", "asset_type": "script", "description": "demo parity tool"})),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_reg.status, StatusCode::OK);

        let r_asearch = server::WebServer::route_request_arc(&get_req("/api/v1/assets/search", &[("q", "demo_tool")]), storage.clone(), &start_time, &None);
        assert_eq!(r_asearch.status, StatusCode::OK);
        assert!(std::str::from_utf8(&r_asearch.body).unwrap().contains("demo_tool.py"));

        // 3. Facts port-check & query
        let r_port = server::WebServer::route_request_arc(&get_req("/api/v1/facts/port-check", &[("port", "59999")]), storage.clone(), &start_time, &None);
        assert_eq!(r_port.status, StatusCode::OK);
        assert!(std::str::from_utf8(&r_port.body).unwrap().contains("recommended_free_ports"));

        let r_fq = server::WebServer::route_request_arc(&get_req("/api/v1/facts/query", &[("q", "pdf"), ("type", "capability")]), storage.clone(), &start_time, &None);
        assert_eq!(r_fq.status, StatusCode::OK);
        assert!(std::str::from_utf8(&r_fq.body).unwrap().contains("answer"));

        // 4. Links audit, repair & mermaid
        let r_laudit = server::WebServer::route_request_arc(&get_req("/api/v1/links/audit", &[]), storage.clone(), &start_time, &None);
        assert_eq!(r_laudit.status, StatusCode::OK);
        let r_lrep = server::WebServer::route_request_arc(&post_req("/api/v1/links/repair", serde_json::json!({})), storage.clone(), &start_time, &None);
        assert_eq!(r_lrep.status, StatusCode::OK);
        let r_lmer = server::WebServer::route_request_arc(&get_req("/api/v1/links/mermaid", &[]), storage.clone(), &start_time, &None);
        assert_eq!(r_lmer.status, StatusCode::OK);
        assert!(std::str::from_utf8(&r_lmer.body).unwrap().contains("graph LR"));

        // 5. Hooks pre, post & generate
        let r_hpre = server::WebServer::route_request_arc(
            &post_req("/api/v1/hooks/pre", serde_json::json!({"tool_name": "write_file", "args": {"file_path": "/root/new/shared_proj/test.py"}})),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_hpre.status, StatusCode::OK);
        let r_hgen = server::WebServer::route_request_arc(&get_req("/api/v1/hooks/generate", &[("client", "agy")]), storage.clone(), &start_time, &None);
        assert_eq!(r_hgen.status, StatusCode::OK);

        // 6. DuckDB Analytics heatmap & trend
        let r_heat = server::WebServer::route_request_arc(&get_req("/api/v1/analytics/heatmap", &[("days", "30")]), storage.clone(), &start_time, &None);
        assert_eq!(r_heat.status, StatusCode::OK);
        let r_trend = server::WebServer::route_request_arc(&get_req("/api/v1/analytics/trend", &[("days", "30")]), storage.clone(), &start_time, &None);
        assert_eq!(r_trend.status, StatusCode::OK);

        // 7. Memories add, search & audit
        let r_madd = server::WebServer::route_request_arc(
            &post_req("/api/v1/memories/add", serde_json::json!({"memory_type": "decision", "content": "parity web memory test"})),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_madd.status, StatusCode::OK);
        let r_madd_alias = server::WebServer::route_request_arc(
            &post_req("/api/v1/memories/add", serde_json::json!({"type": "note", "content": "parity web memory type alias test"})),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_madd_alias.status, StatusCode::OK);
        let madd_alias_body = std::str::from_utf8(&r_madd_alias.body).unwrap();
        assert!(madd_alias_body.contains("\"memory_type\":\"note\""), "{}", madd_alias_body);
        let r_ms = server::WebServer::route_request_arc(&get_req("/api/v1/memories/search", &[("q", "parity"), ("hybrid", "false")]), storage.clone(), &start_time, &None);
        assert_eq!(r_ms.status, StatusCode::OK);
        let ms_body = std::str::from_utf8(&r_ms.body).unwrap();
        assert!(ms_body.contains("parity web memory test"));
        assert!(!ms_body.contains("\"agent-body.recall_receipt.v1\""));
        let r_ms_rc = server::WebServer::route_request_arc(&get_req("/api/v1/memories/search", &[("q", "parity"), ("hybrid", "false"), ("include_receipt", "true")]), storage.clone(), &start_time, &None);
        assert_eq!(r_ms_rc.status, StatusCode::OK);
        let ms_rc_body = std::str::from_utf8(&r_ms_rc.body).unwrap();
        assert!(ms_rc_body.contains("\"receipt\""));
        assert!(ms_rc_body.contains("\"agent-body.recall_receipt.v1\""));
        assert!(ms_rc_body.contains("\"query_sha256\""));
        let r_ma = server::WebServer::route_request_arc(&get_req("/api/v1/memories/audit", &[]), storage.clone(), &start_time, &None);
        assert_eq!(r_ma.status, StatusCode::OK);

        // 7b. Revision chain, CAS 409, evidence_refs, history & retire
        let r_rev1 = server::WebServer::route_request_arc(
            &post_req("/api/v1/memories/add", serde_json::json!({"memory_type": "decision", "content": "revision web memory v1"})),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_rev1.status, StatusCode::OK);
        let r_madd_json: serde_json::Value = serde_json::from_slice(&r_rev1.body).unwrap();
        let m_v1_id = r_madd_json["data"]["id"].as_str().unwrap().to_string();
        assert_eq!(r_madd_json["data"]["version"], 1);

        let r_madd_conflict = server::WebServer::route_request_arc(
            &post_req(
                "/api/v1/memories/add",
                serde_json::json!({"memory_type": "decision", "content": "revision web memory conflict", "supersedes_id": m_v1_id, "expected_version": 9}),
            ),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_madd_conflict.status, StatusCode::CONFLICT);

        let r_madd_v2 = server::WebServer::route_request_arc(
            &post_req(
                "/api/v1/memories/add",
                serde_json::json!({
                    "memory_type": "decision",
                    "content": "revision web memory v2",
                    "supersedes_id": m_v1_id,
                    "expected_version": 1,
                    "evidence_refs": ["file:src/web/server.rs"]
                }),
            ),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_madd_v2.status, StatusCode::OK);
        let r_madd_v2_json: serde_json::Value = serde_json::from_slice(&r_madd_v2.body).unwrap();
        let m_v2_id = r_madd_v2_json["data"]["id"].as_str().unwrap().to_string();
        assert_eq!(r_madd_v2_json["data"]["version"], 2);
        assert_eq!(r_madd_v2_json["data"]["superseded_id"], m_v1_id);
        assert_eq!(r_madd_v2_json["data"]["evidence_refs"][0], "file:src/web/server.rs");

        let r_hist = server::WebServer::route_request_arc(
            &get_req("/api/v1/memories/audit", &[("history_id", m_v1_id.as_str())]),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_hist.status, StatusCode::OK);
        let hist_json: serde_json::Value = serde_json::from_slice(&r_hist.body).unwrap();
        assert_eq!(hist_json["data"]["history"]["total_revisions"], 2);
        assert_eq!(hist_json["data"]["history"]["latest_id"], m_v2_id);

        let r_retire_bad = server::WebServer::route_request_arc(
            &post_req(
                "/api/v1/memories/audit",
                serde_json::json!({"retire_id": m_v2_id, "expected_version": 1}),
            ),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_retire_bad.status, StatusCode::CONFLICT);

        let r_retire_ok = server::WebServer::route_request_arc(
            &post_req(
                "/api/v1/memories/audit",
                serde_json::json!({"retire_id": m_v2_id, "expected_version": 2, "retire_reason": "roundtrip retire"}),
            ),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_retire_ok.status, StatusCode::OK);
        let retire_json: serde_json::Value = serde_json::from_slice(&r_retire_ok.body).unwrap();
        assert_eq!(retire_json["data"]["retire"]["new_status"], "outdated");

        // 8. GC & Session close dry-run
        let r_gc = server::WebServer::route_request_arc(&get_req("/api/v1/env/gc", &[]), storage.clone(), &start_time, &None);
        assert_eq!(r_gc.status, StatusCode::OK);
        let r_sc = server::WebServer::route_request_arc(&post_req("/api/v1/session/close", serde_json::json!({"session_id": "s-test"})), storage.clone(), &start_time, &None);
        assert_eq!(r_sc.status, StatusCode::OK);

        // 9. Locks acquire & wait
        let r_la = server::WebServer::route_request_arc(
            &post_req("/api/v1/locks/acquire", serde_json::json!({"resource_type": "custom", "resource_id": "demo-parity-res", "holder_agent": "agent-1"})),
            storage.clone(),
            &start_time,
            &None,
        );
        assert_eq!(r_la.status, StatusCode::OK);
        assert!(std::str::from_utf8(&r_la.body).unwrap().contains("\"granted\""));
    }

    #[test]
    fn test_web_write_and_gc_auth_enforcement() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite memory init"));
        storage.init().expect("sqlite init");
        let start_time = Instant::now();
        let token = Some("top-secret-token".to_string());

        let make_req = |method: Method, path: &str, bearer: Option<&str>, body: Vec<u8>| -> HttpRequest {
            let mut headers = std::collections::HashMap::new();
            if let Some(t) = bearer {
                headers.insert("authorization".to_string(), format!("Bearer {}", t));
            }
            HttpRequest {
                method,
                path: path.to_string(),
                raw_query: String::new(),
                query_params: Default::default(),
                headers,
                body,
            }
        };

        // 1. 配置 auth_token 时，无 Token 访问各写端点与 GC 必须返回 401
        let protected = [
            (Method::Post, "/api/v1/assets/register", b"{}".to_vec()),
            (Method::Post, "/api/v1/memories/add", br#"{"content":"test memory"}"#.to_vec()),
            (Method::Post, "/api/v1/analytics/export", b"{}".to_vec()),
            (Method::Post, "/api/v1/demo/reset", b"{}".to_vec()),
            (Method::Get, "/api/v1/env/gc", vec![]),
        ];
        for (m, p, b) in &protected {
            let r_unauth = server::WebServer::route_request_arc(
                &make_req(m.clone(), p, None, b.clone()),
                storage.clone(),
                &start_time,
                &token,
            );
            assert_eq!(r_unauth.status, StatusCode::UNAUTHORIZED, "端点 {} {} 无 Token 应返回 401", m.as_str(), p);
        }

        // 2. 携带正确 Token 放行
        let r_ok = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/env/gc", Some("top-secret-token"), vec![]),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_ok.status, StatusCode::OK);

        // 3. 非回环暴露且未配置 Token 时，写端点与 GC 必须返回 403 Forbidden
        let r_forbidden = server::WebServer::route_request_arc_with_policy(
            &make_req(Method::Post, "/api/v1/memories/add", None, br#"{"content":"remote write"}"#.to_vec()),
            storage.clone(),
            &start_time,
            &None,
            true,
        );
        assert_eq!(r_forbidden.status, StatusCode::FORBIDDEN);

        // 只读健康检查仍可正常访问
        let r_health = server::WebServer::route_request_arc_with_policy(
            &make_req(Method::Get, "/api/v1/health", None, vec![]),
            storage,
            &start_time,
            &None,
            true,
        );
        assert_eq!(r_health.status, StatusCode::OK);
    }

    #[test]
    fn test_metrics_endpoint_prometheus_format_and_trace_headers() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite mem"));
        storage.init().expect("init");
        let start_time = Instant::now();

        let mut headers = std::collections::HashMap::new();
        headers.insert(
            "traceparent".to_string(),
            "00-abcdef0123456789abcdef0123456789-1122334455667788-01".to_string(),
        );
        let req = HttpRequest {
            method: Method::Get,
            path: "/metrics".to_string(),
            raw_query: String::new(),
            query_params: Default::default(),
            headers,
            body: Vec::new(),
        };
        let resp = server::WebServer::route_request_arc(&req, storage, &start_time, &None);
        assert_eq!(resp.status, StatusCode::OK);
        assert_eq!(
            resp.headers.get("Content-Type").map(String::as_str),
            Some("text/plain; version=0.0.4; charset=utf-8")
        );
        assert_eq!(
            resp.headers.get("X-Trace-Id").map(String::as_str),
            Some("abcdef0123456789abcdef0123456789")
        );
        let tp_out = resp.headers.get("traceparent").expect("traceparent header");
        assert!(tp_out.starts_with("00-abcdef0123456789abcdef0123456789-"));
        let body = std::str::from_utf8(&resp.body).expect("utf8");
        assert!(body.contains("agent_body_wait_event_duration_seconds_bucket"));
        assert!(body.contains("agent_body_process_rss_bytes"));

        // /api/v1/metrics 与 /metrics 语义完全对齐
        let api_req = HttpRequest {
            method: Method::Get,
            path: "/api/v1/metrics".to_string(),
            raw_query: String::new(),
            query_params: Default::default(),
            headers: Default::default(),
            body: Vec::new(),
        };
        let storage2 = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite mem 2"));
        storage2.init().expect("init 2");
        let api_resp = server::WebServer::route_request_arc(&api_req, storage2, &start_time, &None);
        assert_eq!(api_resp.status, StatusCode::OK);
        assert!(api_resp.headers.contains_key("X-Trace-Id"));
        assert!(std::str::from_utf8(&api_resp.body)
            .expect("utf8 api")
            .contains("agent_body_homeostasis_score"));

        // 404 未匹配路由也必须回显 X-Trace-Id 与 traceparent
        let mut nf_headers = std::collections::HashMap::new();
        nf_headers.insert("x-trace-id".to_string(), "nf-trace-1234567890".to_string());
        let nf_req = HttpRequest {
            method: Method::Get,
            path: "/api/v1/body/nonexistent-route".to_string(),
            raw_query: String::new(),
            query_params: Default::default(),
            headers: nf_headers,
            body: Vec::new(),
        };
        let storage3 = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite mem 3"));
        storage3.init().expect("init 3");
        let nf_resp = server::WebServer::route_request_arc(&nf_req, storage3, &start_time, &None);
        assert_eq!(nf_resp.status, StatusCode::NOT_FOUND);
        assert!(nf_resp.headers.contains_key("X-Trace-Id"));
        assert!(nf_resp.headers.contains_key("traceparent"));
    }

    fn strip_js_comments(src: &str) -> String {
        let mut out = String::with_capacity(src.len());
        let mut chars = src.chars().peekable();
        let mut quote: Option<char> = None;
        let mut escaped = false;
        while let Some(c) = chars.next() {
            if let Some(q) = quote {
                out.push(c);
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == q {
                    quote = None;
                }
                continue;
            }
            if c == '"' || c == '\'' || c == '`' {
                quote = Some(c);
                out.push(c);
                continue;
            }
            if c == '/' {
                match chars.peek().copied() {
                    Some('/') => {
                        chars.next();
                        for nc in chars.by_ref() {
                            if nc == '\n' {
                                out.push('\n');
                                break;
                            }
                        }
                        continue;
                    }
                    Some('*') => {
                        chars.next();
                        let mut prev = '\0';
                        for nc in chars.by_ref() {
                            if nc == '\n' {
                                out.push('\n');
                            }
                            if prev == '*' && nc == '/' {
                                break;
                            }
                            prev = nc;
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            out.push(c);
        }
        out
    }

    fn extract_fetch_arg_slices(cleaned: &str) -> Vec<(usize, String)> {
        let bytes = cleaned.as_bytes();
        let mut results = Vec::new();
        let mut i = 0usize;
        while i + 5 <= bytes.len() {
            if bytes[i..].starts_with(b"fetch") {
                let prev_ok = i == 0 || !matches!(bytes[i - 1], b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'$' | b'.');
                if prev_ok {
                    let mut j = i + 5;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == b'(' {
                        let start = i;
                        let mut depth = 0i32;
                        let mut k = j;
                        let mut quote: Option<u8> = None;
                        let mut escaped = false;
                        while k < bytes.len() {
                            let b = bytes[k];
                            if let Some(q) = quote {
                                if escaped {
                                    escaped = false;
                                } else if b == b'\\' {
                                    escaped = true;
                                } else if b == q {
                                    quote = None;
                                }
                            } else if b == b'"' || b == b'\'' || b == b'`' {
                                quote = Some(b);
                            } else if b == b'(' {
                                depth += 1;
                            } else if b == b')' {
                                depth -= 1;
                                if depth == 0 {
                                    k += 1;
                                    break;
                                }
                            }
                            k += 1;
                        }
                        let line = cleaned[..start].matches('\n').count() + 1;
                        results.push((line, cleaned[start..k.min(cleaned.len())].to_string()));
                        i = k;
                        continue;
                    }
                }
            }
            i += 1;
        }
        results
    }

    #[test]
    fn test_web_frontend_auth_and_sse_contract() {
        let modules = [
            ("01_core.js", assets::JS_CORE),
            ("02_topology_facts.js", assets::JS_TOPOLOGY_FACTS),
            ("03_locks_eco_gov.js", assets::JS_LOCKS_ECO_GOV),
            ("04_demo_bench_audit.js", assets::JS_DEMO_BENCH_AUDIT),
            ("05_body.js", assets::JS_BODY),
            ("06_active_sessions.js", assets::JS_ACTIVE_SESSIONS),
        ];

        for (name, raw) in modules {
            let cleaned = strip_js_comments(raw);
            let compact: String = cleaned.chars().filter(|c| !c.is_whitespace()).collect();
            assert!(
                !compact.contains("newEventSource("),
                "{name} 禁止使用原生 EventSource（无法携带 Authorization: Bearer），请改用 createAuthSSE()"
            );

            if name != "01_core.js" {
                for (line, call_slice) in extract_fetch_arg_slices(&cleaned) {
                    assert!(
                        call_slice.contains("buildAuthHeaders") || call_slice.contains("Authorization"),
                        "{name}:{line} 发现未携带 buildAuthHeaders()/Authorization 的裸 fetch 调用: {call_slice}"
                    );
                }
            }
        }

        let bundle = strip_js_comments(assets::app_js());
        assert!(
            bundle.contains("createAuthSSE(\"/api/v1/stream\""),
            "全局 SSE 必须通过 createAuthSSE(\"/api/v1/stream\", ...) 建连"
        );
        assert!(
            bundle.contains("createAuthSSE(") && bundle.contains("/api/v1/sessions/stream"),
            "活跃会话 SSE 必须通过 createAuthSSE(..., ...) 订阅 /api/v1/sessions/stream"
        );
        let prompt_start = bundle
            .find("function promptAuthToken(")
            .expect("01_core.js must define promptAuthToken");
        let prompt_tail: String = bundle[prompt_start..].chars().take(800).collect();
        assert!(
            prompt_tail.contains("initSSE") && prompt_tail.contains("reconnectSessionsSSE"),
            "promptAuthToken 更新 Token 后必须触发 initSSE() 与 reconnectSessionsSSE() 自动重连"
        );
    }

    #[test]
    fn test_web_env_gc_read_only_get_and_post_policy() {
        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite memory init"));
        storage.init().expect("sqlite init");
        let start_time = Instant::now();
        let token = Some("gc-test-token".to_string());

        let make_req = |method: Method, path: &str, raw_query: &str, body: Vec<u8>| -> HttpRequest {
            let mut headers = std::collections::HashMap::new();
            headers.insert("authorization".to_string(), "Bearer gc-test-token".to_string());
            if !body.is_empty() {
                headers.insert("content-type".to_string(), "application/json".to_string());
            }
            let mut query_params = std::collections::HashMap::new();
            if !raw_query.is_empty() {
                for pair in raw_query.split('&') {
                    let mut kv = pair.splitn(2, '=');
                    query_params.insert(
                        kv.next().unwrap_or("").to_string(),
                        kv.next().unwrap_or("").to_string(),
                    );
                }
            }
            HttpRequest {
                method,
                path: path.to_string(),
                raw_query: raw_query.to_string(),
                query_params,
                headers,
                body,
            }
        };

        // 1. GET /api/v1/env/gc?apply=true 必须被 405 Method Not Allowed 拦截，并携带 Allow: POST
        let r_get_apply = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/env/gc", "apply=true", vec![]),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_get_apply.status, StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(r_get_apply.headers.get("Allow").map(String::as_str), Some("POST"));

        // 2. GET /api/v1/env/gc 严格只读 dry_run=true 返回 200
        let r_get_dry = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/env/gc", "", vec![]),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_get_dry.status, StatusCode::OK);

        // 3. POST /api/v1/env/gc {"apply": false} 走 dry-run 返回 200
        let r_post_dry = server::WebServer::route_request_arc(
            &make_req(Method::Post, "/api/v1/env/gc", "", br#"{"apply":false}"#.to_vec()),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_post_dry.status, StatusCode::OK);

        // 4. POST /api/v1/env/gc {"apply": true} 无一次性 approval_token 必须返回 403 且审计 blocked
        let r_post_apply = server::WebServer::route_request_arc(
            &make_req(Method::Post, "/api/v1/env/gc", "", br#"{"apply":true}"#.to_vec()),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_post_apply.status, StatusCode::FORBIDDEN);
        let audits = crate::storage::Storage::new(storage)
            .query_audit_events(&crate::storage::models::AuditQueryFilter {
                domain: Some("IN_AGENT".to_string()),
                category: Some("web_api".to_string()),
                outcome: Some("blocked".to_string()),
                limit: 20,
                ..Default::default()
            })
            .expect("query gc blocked audit");
        assert!(audits.iter().any(|e| e.target_id == "/api/v1/env/gc"));
    }

    #[test]
    fn test_web_ecosystem_artifacts_sync_requires_auth_and_new_routes_enforce_pdp() {
        let storage = std::sync::Arc::new(
            SqliteStorageProvider::open_in_memory().expect("sqlite memory init"),
        );
        storage.init().expect("sqlite init");
        let start_time = Instant::now();
        let token = Some("guard-token".to_string());

        let make_req = |method: Method, path: &str, raw_query: &str, body: Vec<u8>, auth: Option<&str>| {
            let mut headers = std::collections::HashMap::new();
            headers.insert("content-type".to_string(), "application/json".to_string());
            if let Some(t) = auth {
                headers.insert("authorization".to_string(), format!("Bearer {}", t));
            }
            let query_params = raw_query
                .split('&')
                .filter(|s| !s.is_empty())
                .filter_map(|kv| {
                    let (k, v) = kv.split_once('=')?;
                    Some((k.to_string(), v.to_string()))
                })
                .collect();
            HttpRequest {
                method,
                path: path.to_string(),
                raw_query: raw_query.to_string(),
                query_params,
                headers,
                body,
            }
        };

        // 1. BUG-001: loopback 配 auth_token 时 GET ?sync=true 无 token 返回 401；只读 GET 返回 200；带 token ?sync=true 返回 200
        let r_unauth_sync = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/ecosystem/artifacts", "sync=true", vec![], None),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_unauth_sync.status, StatusCode::UNAUTHORIZED);

        let r_readonly = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/ecosystem/artifacts", "", vec![], None),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_readonly.status, StatusCode::OK);

        let r_auth_sync = server::WebServer::route_request_arc(
            &make_req(
                Method::Get,
                "/api/v1/ecosystem/artifacts",
                "sync=true",
                vec![],
                Some("guard-token"),
            ),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_auth_sync.status, StatusCode::OK);

        // 2. BUG-002: L3 禁区目标拦截（fact_asset_upsert /etc/shadow）
        let r_l3 = server::WebServer::route_request_arc(
            &make_req(
                Method::Post,
                "/api/v1/facts/manual/asset",
                "",
                br#"{"path":"/etc/shadow","asset_type":"file"}"#.to_vec(),
                Some("guard-token"),
            ),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_l3.status, StatusCode::FORBIDDEN);

        // 3. BUG-002: L2 skill_vault_park 在默认空 allowed_actions 下被 fail-closed 拦截返回 403
        let r_park = server::WebServer::route_request_arc(
            &make_req(
                Method::Post,
                "/api/v1/skills/vault/park",
                "",
                br#"{"skill_name":"demo-skill"}"#.to_vec(),
                Some("guard-token"),
            ),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_park.status, StatusCode::FORBIDDEN);
        let park_json: serde_json::Value =
            serde_json::from_slice(&r_park.body).expect("parse park 403");
        assert!(
            park_json["message"]
                .as_str()
                .unwrap_or("")
                .contains("skill_vault_park"),
            "unexpected park 403 body: {park_json}"
        );

        // 4. BUG-002: L2 session_reclaim {"apply":true} 在默认空 allowed_actions 下返回 403，{"dry_run":true} 放行
        let r_reclaim_apply = server::WebServer::route_request_arc(
            &make_req(
                Method::Post,
                "/api/v1/sessions/s1/reclaim",
                "",
                br#"{"apply":true}"#.to_vec(),
                Some("guard-token"),
            ),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_reclaim_apply.status, StatusCode::FORBIDDEN);
        let reclaim_json: serde_json::Value =
            serde_json::from_slice(&r_reclaim_apply.body).expect("parse reclaim 403");
        assert!(
            reclaim_json["message"]
                .as_str()
                .unwrap_or("")
                .contains("session_reclaim"),
            "unexpected reclaim 403 body: {reclaim_json}"
        );

        let r_reclaim_dry = server::WebServer::route_request_arc(
            &make_req(
                Method::Post,
                "/api/v1/sessions/s1/reclaim",
                "",
                br#"{"dry_run":true}"#.to_vec(),
                Some("guard-token"),
            ),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_reclaim_dry.status, StatusCode::OK);

        // 5. BUG-007: contradictory {"apply":true,"dry_run":true} 必须返回 400
        let r_reclaim_conflict = server::WebServer::route_request_arc(
            &make_req(
                Method::Post,
                "/api/v1/sessions/s1/reclaim",
                "",
                br#"{"apply":true,"dry_run":true}"#.to_vec(),
                Some("guard-token"),
            ),
            storage,
            &start_time,
            &token,
        );
        assert_eq!(r_reclaim_conflict.status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn test_r2_http_policy_guard_routes_and_keys() {
        let storage = std::sync::Arc::new(
            SqliteStorageProvider::open_in_memory().expect("sqlite memory init"),
        );
        storage.init().expect("sqlite init");
        let start_time = Instant::now();
        let token = Some("guard-token".to_string());

        let make_req = |method: Method, path: &str, query: &str, body: &[u8]| {
            let mut headers = std::collections::HashMap::new();
            headers.insert("authorization".to_string(), "Bearer guard-token".to_string());
            headers.insert("content-type".to_string(), "application/json".to_string());
            let mut query_params = std::collections::HashMap::new();
            for pair in query.split('&').filter(|p| !p.is_empty()) {
                if let Some((k, v)) = pair.split_once('=') {
                    query_params.insert(k.to_string(), v.to_string());
                }
            }
            HttpRequest {
                method,
                path: path.to_string(),
                raw_query: query.to_string(),
                query_params,
                headers,
                body: body.to_vec(),
            }
        };

        // 1. session/close dry-run defaults to true -> allowed; dry_run=false -> L2 403
        let r_sc_dry = server::WebServer::route_request_arc(
            &make_req(Method::Post, "/api/v1/session/close", "", br#"{"session_id":"s-r2"}"#),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_sc_dry.status, StatusCode::OK);
        let r_sc_live = server::WebServer::route_request_arc(
            &make_req(
                Method::Post,
                "/api/v1/session/close",
                "",
                br#"{"session_id":"s-r2","clean_temp":true,"dry_run":false}"#,
            ),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_sc_live.status, StatusCode::FORBIDDEN);

        // 2. Newly covered L1/L3 routes & missing pick_str keys block L3 targets
        for (method, path, body) in [
            (Method::Post, "/api/v1/assets/scan", br#"{"path":"/Users/dev/.ssh"}"#.as_slice()),
            (Method::Post, "/api/v1/memories/override", br#"{"winner_id":"/etc/shadow"}"#.as_slice()),
            (Method::Delete, "/api/v1/facts/nodes", br#"{"node_id":"/Users/dev/.ssh/id_rsa"}"#.as_slice()),
            (Method::Post, "/api/v1/facts/edges/feedback", br#"{"source_id":"term:a","target_id":"term:b","relation":"causes","outcome":"confirmed","pre_state":"/etc/shadow"}"#.as_slice()),
            (Method::Post, "/api/v1/skills/vault/park", br#"{"skill":"ok","path":"/etc/sudoers","dry_run":true}"#.as_slice()),
            (Method::Post, "/api/v1/memories/%2Fetc%2Fshadow/demote", br#"{}"#.as_slice()),
        ] {
            let r = server::WebServer::route_request_arc(
                &make_req(method, path, "", body),
                storage.clone(),
                &start_time,
                &token,
            );
            assert_eq!(r.status, StatusCode::FORBIDDEN, "expected 403 for {}", path);
        }

        // 3. Case-insensitive GET /api/v1/env/gc?apply=TRUE -> 405
        let r_gc = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/env/gc", "apply=TRUE", b""),
            storage,
            &start_time,
            &token,
        );
        assert_eq!(r_gc.status, StatusCode::METHOD_NOT_ALLOWED);
    }

    #[test]
    fn test_side_effect_post_routes_and_legacy_get_deprecation_headers() {
        let storage = std::sync::Arc::new(
            SqliteStorageProvider::open_in_memory().expect("sqlite memory init"),
        );
        storage.init().expect("sqlite init");
        let start_time = Instant::now();
        let token = Some("dep-token".to_string());

        let make_req = |method: Method, path: &str, raw_query: &str, body: &[u8], auth: Option<&str>| {
            let query_params = raw_query
                .split('&')
                .filter(|s| !s.is_empty())
                .filter_map(|kv| {
                    let (k, v) = kv.split_once('=')?;
                    Some((k.to_string(), v.to_string()))
                })
                .collect();
            let mut headers = std::collections::HashMap::new();
            if let Some(t) = auth {
                headers.insert("authorization".to_string(), format!("Bearer {}", t));
            }
            if !body.is_empty() {
                headers.insert("content-type".to_string(), "application/json".to_string());
            }
            HttpRequest {
                method,
                path: path.to_string(),
                raw_query: raw_query.to_string(),
                query_params,
                headers,
                body: body.to_vec(),
            }
        };

        // 1. POST /api/v1/ecosystem/artifacts/sync: unauth -> 401, auth -> 200 with sync_report
        let r_sync_unauth = server::WebServer::route_request_arc(
            &make_req(Method::Post, "/api/v1/ecosystem/artifacts/sync", "", b"{}", None),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_sync_unauth.status, StatusCode::UNAUTHORIZED);

        let r_sync_auth = server::WebServer::route_request_arc(
            &make_req(Method::Post, "/api/v1/ecosystem/artifacts/sync", "", b"{}", Some("dep-token")),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_sync_auth.status, StatusCode::OK);
        let sync_body = String::from_utf8_lossy(&r_sync_auth.body);
        assert!(sync_body.contains("\"sync_report\""));
        assert!(!r_sync_auth.headers.contains_key("Deprecation"));

        // 2. POST /api/v1/links/mermaid: unauth -> 401, auth -> 200
        let r_m_unauth = server::WebServer::route_request_arc(
            &make_req(Method::Post, "/api/v1/links/mermaid", "", br#"{"discover_semantic":true}"#, None),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_m_unauth.status, StatusCode::UNAUTHORIZED);

        let r_m_auth = server::WebServer::route_request_arc(
            &make_req(Method::Post, "/api/v1/links/mermaid", "", br#"{"discover_semantic":true}"#, Some("dep-token")),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_m_auth.status, StatusCode::OK);
        assert!(!r_m_auth.headers.contains_key("Deprecation"));

        // 3. Legacy side-effect GETs return 200 + RFC 8594 Deprecation/Link headers
        let r_legacy_sync = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/ecosystem/artifacts", "sync=true", b"", Some("dep-token")),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_legacy_sync.status, StatusCode::OK);
        assert_eq!(r_legacy_sync.headers.get("Deprecation").map(String::as_str), Some("true"));
        assert!(r_legacy_sync.headers.contains_key("Link"));

        let r_legacy_mermaid = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/links/mermaid", "discover_semantic=true", b"", Some("dep-token")),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_legacy_mermaid.status, StatusCode::OK);
        assert_eq!(r_legacy_mermaid.headers.get("Deprecation").map(String::as_str), Some("true"));
        assert!(r_legacy_mermaid.headers.contains_key("Link"));

        // 4. Read-only GETs must not carry Deprecation headers
        let r_ro_artifacts = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/ecosystem/artifacts", "", b"", Some("dep-token")),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(r_ro_artifacts.status, StatusCode::OK);
        assert!(!r_ro_artifacts.headers.contains_key("Deprecation"));

        let r_ro_mermaid = server::WebServer::route_request_arc(
            &make_req(Method::Get, "/api/v1/links/mermaid", "", b"", Some("dep-token")),
            storage,
            &start_time,
            &token,
        );
        assert_eq!(r_ro_mermaid.status, StatusCode::OK);
        assert!(!r_ro_mermaid.headers.contains_key("Deprecation"));
    }

    #[test]
    fn test_web_links_repair_honors_apply_flag() {
        use crate::storage::models::{AssetRecord, LinkRecord};

        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
        storage.init().expect("init");
        let start_time = Instant::now();
        let token = Some("repair-tok".to_string());

        let dir = tempfile::tempdir().expect("tempdir");
        let src_file = dir.path().join("caller.py");
        let missing_target = dir.path().join("old_utils.py");
        let candidate_target = dir.path().join("new_utils.py");
        std::fs::write(&src_file, format!("import {}\n", missing_target.to_string_lossy())).expect("write src");
        std::fs::write(&candidate_target, "# new utils\n").expect("write candidate");

        storage.upsert_asset(&AssetRecord {
            id: "asset_web_repair_1".to_string(),
            path: candidate_target.to_string_lossy().to_string(),
            asset_type: "script".to_string(),
            owner: "test".to_string(),
            security_level: "internal".to_string(),
            scan_tier: "deep".to_string(),
            description: Some("new utils".to_string()),
            desc_kv: serde_json::json!({}),
            usage: None,
            size_bytes: Some(12),
            file_count: Some(1),
            tags: vec![],
            status: "active".to_string(),
        }).expect("upsert candidate");

        storage.add_link(&LinkRecord {
            id: None,
            source_type: "asset".to_string(),
            source_id: src_file.to_string_lossy().to_string(),
            target_type: "asset".to_string(),
            target_id: missing_target.to_string_lossy().to_string(),
            relation: "depends_on".to_string(),
            confidence: 0.9,
            auto_discovered: true,
            line_number: Some(1),
            snippet: Some(format!("import {}", missing_target.to_string_lossy())),
            provenance: Some("test".to_string()),
            created_at: None,
        }).expect("add broken link");

        let make_post = |raw_query: &str, body: Vec<u8>| HttpRequest {
            method: Method::Post,
            path: "/api/v1/links/repair".to_string(),
            raw_query: raw_query.to_string(),
            query_params: if raw_query == "apply=true" {
                [("apply".to_string(), "true".to_string())].into_iter().collect()
            } else {
                Default::default()
            },
            headers: [
                ("content-type".to_string(), "application/json".to_string()),
                ("authorization".to_string(), "Bearer repair-tok".to_string()),
            ]
            .into_iter()
            .collect(),
            body,
        };

        // 1. Default preview (apply=false): must NOT modify file
        let preview = server::WebServer::route_request_arc(
            &make_post("", b"{}".to_vec()),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(preview.status, StatusCode::OK);
        let p_json: serde_json::Value = serde_json::from_slice(&preview.body).expect("preview json");
        assert_eq!(p_json["data"]["reparable_count"].as_u64(), Some(1));
        assert_eq!(p_json["data"]["applied_count"].as_u64(), Some(0));
        assert!(std::fs::read_to_string(&src_file).expect("read src").contains("old_utils.py"));

        // 2. Explicit apply=true via route_request_arc with default policy must be blocked (L2 fail-closed -> 403)
        let denied = server::WebServer::route_request_arc(
            &make_post("", br#"{"apply":true}"#.to_vec()),
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(denied.status, StatusCode::FORBIDDEN);
        assert!(std::fs::read_to_string(&src_file).expect("read src").contains("old_utils.py"));

        // 3. Direct handler invocation with apply=true via JSON body must apply and update file
        let applied = parity_api::handle_links_repair(
            &make_post("", br#"{"apply":true}"#.to_vec()),
            storage,
        );
        assert_eq!(applied.status, StatusCode::OK);
        let a_json: serde_json::Value = serde_json::from_slice(&applied.body).expect("applied json");
        assert_eq!(a_json["data"]["applied_count"].as_u64(), Some(1));
        assert!(std::fs::read_to_string(&src_file).expect("read src").contains("new_utils.py"));
    }

    #[test]
    fn test_web_body_evolution_get_and_snapshot_post() {
        use agent_body_sdk::EventQueryFilter;
        use crate::storage::capabilities::EventLogStore;

        let storage = std::sync::Arc::new(SqliteStorageProvider::open_in_memory().expect("sqlite"));
        storage.init().expect("init");
        let start_time = Instant::now();
        let token = Some("evo-token".to_string());

        let mut headers = std::collections::HashMap::new();
        headers.insert("authorization".to_string(), "Bearer evo-token".to_string());
        headers.insert("content-type".to_string(), "application/json".to_string());

        let get_req = HttpRequest {
            method: Method::Get,
            path: "/api/v1/body/evolution".to_string(),
            raw_query: "window=7d&history=5".to_string(),
            query_params: [
                ("window".to_string(), "7d".to_string()),
                ("history".to_string(), "5".to_string()),
            ]
            .into_iter()
            .collect(),
            headers: headers.clone(),
            body: Vec::new(),
        };
        let get_resp = server::WebServer::route_request_arc(
            &get_req,
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(get_resp.status, StatusCode::OK);
        let get_json: serde_json::Value =
            serde_json::from_slice(&get_resp.body).expect("evolution get json");
        assert_eq!(get_json["data"]["claims"].as_array().map(|a| a.len()), Some(10));
        assert_eq!(get_json["data"]["scoring_model"].as_str(), Some("v2_endgame"));
        assert_eq!(get_json["data"]["pillar_scores"].as_array().map(|a| a.len()), Some(4));
        assert_eq!(get_json["data"]["guardrails"].as_array().map(|a| a.len()), Some(3));
        assert_eq!(get_json["data"]["window"].as_str(), Some("7d"));

        // Read-only GET must not write snapshots
        let before = storage
            .event_query(&EventQueryFilter {
                stream: Some("evolution_obs".to_string()),
                ..Default::default()
            })
            .expect("query before");
        assert!(before.is_empty());

        // POST /api/v1/body/evolution/snapshot persists snapshot to kernel_event_log stream "evolution_obs"
        let post_req = HttpRequest {
            method: Method::Post,
            path: "/api/v1/body/evolution/snapshot".to_string(),
            raw_query: String::new(),
            query_params: std::collections::HashMap::new(),
            headers,
            body: br#"{"window":"7d","history":5}"#.to_vec(),
        };
        let post_resp = server::WebServer::route_request_arc(
            &post_req,
            storage.clone(),
            &start_time,
            &token,
        );
        assert_eq!(post_resp.status, StatusCode::OK);
        let post_json: serde_json::Value =
            serde_json::from_slice(&post_resp.body).expect("evolution post json");
        assert!(post_json["data"]["snapshot_id"]
            .as_str()
            .map(|s| !s.is_empty())
            .unwrap_or(false));
        assert_eq!(
            post_json["data"]["report"]["claims"]
                .as_array()
                .map(|a| a.len()),
            Some(10)
        );
        let after = storage
            .event_query(&EventQueryFilter {
                stream: Some("evolution_obs".to_string()),
                ..Default::default()
            })
            .expect("query after");
        assert_eq!(after.len(), 1);
    }
}
