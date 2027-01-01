use agent_body::api::mcp::McpServer;
use agent_body::api::mcp_schemas::{is_body_state_domain_tool, tool_schemas_for_profile};
use agent_body::body::agent_identity::AgentIdentity;
use agent_body::config::McpToolProfile;
use agent_body::ecosystem::role_pack::init_role_pack_scaffold;
use agent_body::ecosystem::role_pack_workbench::diff_role_packs;
use agent_body::hooks::bus::{BusContext, BusInvocation, BusPrimitive, ClientCapabilityProfile, ReflexMiddleware};
use agent_body::hooks::middleware::trajectory_distill::DistillPostMiddleware;
use agent_body::links::audit::LinkAuditor;
use agent_body::links::LinksEngine;
use agent_body::storage::Storage;
use agent_body::web::http::{HttpRequest, Method, StatusCode};
use agent_body::web::server::WebServer;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::sync::Arc;
use std::time::Instant;

fn call_rpc(server: &McpServer, payload: Value) -> Value {
    let raw = server
        .handle_message(&payload.to_string())
        .expect("JSON-RPC response");
    serde_json::from_str(&raw).expect("valid JSON")
}

fn call_tool(server: &McpServer, id: u64, name: &str, args: Value) -> (bool, String) {
    let resp = call_rpc(
        server,
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {
                "name": name,
                "arguments": args
            }
        }),
    );
    assert!(resp.get("error").is_none(), "protocol error: {resp}");
    let result = resp.get("result").expect("result");
    let is_err = result.get("isError").and_then(Value::as_bool).unwrap_or(true);
    let text = result["content"][0]["text"].as_str().unwrap_or("").to_string();
    (is_err, text)
}

fn call_web(
    storage: &Storage,
    start: &Instant,
    method: Method,
    path: &str,
    raw_query: &str,
    body: Option<Value>,
) -> (StatusCode, String, Value) {
    let mut headers = HashMap::new();
    headers.insert("host".to_string(), "127.0.0.1:8765".to_string());
    let mut query_params = HashMap::new();
    for pair in raw_query.split('&').filter(|s| !s.is_empty()) {
        if let Some((k, v)) = pair.split_once('=') {
            query_params.insert(k.to_string(), v.to_string());
        } else {
            query_params.insert(pair.to_string(), String::new());
        }
    }
    let raw_body = match body {
        Some(v) => {
            headers.insert("content-type".to_string(), "application/json".to_string());
            serde_json::to_vec(&v).expect("json body")
        }
        None => Vec::new(),
    };
    let req = HttpRequest {
        method,
        path: path.to_string(),
        raw_query: raw_query.to_string(),
        query_params,
        headers,
        body: raw_body,
    };
    let resp = WebServer::route_request_storage_with_policy_and_port(
        &req,
        storage.clone(),
        start,
        &None,
        false,
        Some(8765),
    );
    let raw_resp = String::from_utf8_lossy(&resp.to_bytes()).to_string();
    let text = String::from_utf8_lossy(&resp.body).to_string();
    let parsed = serde_json::from_str::<Value>(&text).unwrap_or_else(|_| json!({ "raw": text }));
    (resp.status, raw_resp, parsed)
}

#[test]
fn w8_mcp_annotations_budgets_and_contracts() {
    // 1. Annotations present on 100% of tools in every profile, within byte budgets
    for (profile, expected_len) in [
        (McpToolProfile::Core, 10usize),
        (McpToolProfile::Dev, 21usize),
        (McpToolProfile::Ops, 23usize),
        (McpToolProfile::Full, 47usize),
    ] {
        let tools = tool_schemas_for_profile(profile);
        assert_eq!(tools.len(), expected_len, "profile {profile:?} count");
        let total_bytes = serde_json::to_string(&tools).expect("serialize").len();
        if profile == McpToolProfile::Core {
            assert!(total_bytes < 4096, "core={total_bytes} >= 4096");
        }
        for t in &tools {
            let name = t["name"].as_str().expect("name");
            let ann = t.get("annotations").and_then(Value::as_object).unwrap_or_else(|| {
                panic!("tool {name} in {profile:?} missing annotations object")
            });
            assert!(ann.contains_key("readOnlyHint"), "{name} missing readOnlyHint");
            if matches!(profile, McpToolProfile::Dev | McpToolProfile::Ops)
                && is_body_state_domain_tool(name)
            {
                let bytes = serde_json::to_string(t).expect("serialize tool").len();
                assert!(bytes <= 4075, "{name} in {profile:?} = {bytes} > 4075");
            }
            if profile == McpToolProfile::Full && !is_body_state_domain_tool(name) {
                for key in ["readOnlyHint", "destructiveHint", "idempotentHint", "openWorldHint"] {
                    assert!(ann.contains_key(key), "full {name} missing {key}");
                }
            }
        }
    }

    // 2. approval_request maps check_action + target and defaults ttl_secs to 300
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let storage = Storage::open(&tmp.path().join("body.db")).expect("storage");
    let server = McpServer::new(storage.clone());
    let (is_err, txt) = call_tool(
        &server,
        1,
        "body_governance",
        json!({
            "action": "approval_request",
            "check_action": "env_gc",
            "target": "/tmp/audit_test",
            "reason": "w8 contract check"
        }),
    );
    assert!(!is_err, "approval_request failed: {txt}");
    let req_json: Value = serde_json::from_str(&txt).expect("approval json");
    assert_eq!(req_json["action"].as_str(), Some("env_gc"));
    assert_eq!(req_json["target"].as_str(), Some("/tmp/audit_test"));
    let created = chrono::DateTime::parse_from_rfc3339(
        req_json["created_at"].as_str().expect("created_at"),
    )
    .expect("parse created_at");
    let expires = chrono::DateTime::parse_from_rfc3339(
        req_json["expires_at"].as_str().expect("expires_at"),
    )
    .expect("parse expires_at");
    assert_eq!((expires - created).num_seconds(), 300, "default ttl_secs should be 300");

    // 3. body_session_close({}) succeeds as preview (dry_run=true default);
    //    explicit clean_temp=true & dry_run=false still hits L2 PDP guard.
    let (close_preview_err, close_preview_txt) =
        call_tool(&server, 2, "body_session_close", json!({}));
    assert!(!close_preview_err, "body_session_close({{}}) should preview safely: {close_preview_txt}");
    let preview_val: Value = serde_json::from_str(&close_preview_txt).expect("preview json");
    assert_eq!(preview_val["is_dry_run"].as_bool(), Some(true));

    let (close_real_err, close_real_txt) = call_tool(
        &server,
        3,
        "body_session_close",
        json!({"session_id": "s-test", "clean_temp": true, "dry_run": false}),
    );
    assert!(
        close_real_err
            && close_real_txt.contains("session_close_clean")
            && (close_real_txt.contains("policy decision denied")
                || close_real_txt.contains("L2")
                || close_real_txt.contains("approval")
                || close_real_txt.contains("审批")),
        "expected PDP deny for explicit clean_temp=true,dry_run=false, got err={close_real_err} txt={close_real_txt}"
    );
}

#[test]
fn w8_gateway_distill_persists_redacted_full_log_pointer() {
    let mw = DistillPostMiddleware::new(20, 1024);
    let mut ctx = BusContext::new("mcp.post");
    let mut raw = String::new();
    for i in 0..120 {
        raw.push_str(&format!("line {i:03} token=sk-1234567890abcdefghijklmnop payload_data_here\n"));
    }
    ctx.metadata.insert("response_text".to_string(), Value::String(raw));
    ctx.metadata.insert("exit_code".to_string(), json!(0));
    let mut ident = AgentIdentity::anonymous();
    ident.session_id = "w8-distill".to_string();
    let inv = BusInvocation::new(
        "tr-w8",
        "bus.invoke",
        ident,
        ClientCapabilityProfile::default(),
        BusPrimitive::Guard,
        "run_command",
        json!({}),
    );
    mw.handle(&mut ctx, &inv);
    assert_eq!(ctx.metadata.get("distilled").and_then(Value::as_bool), Some(true));
    let out_text = ctx
        .metadata
        .get("response_text")
        .and_then(Value::as_str)
        .expect("response_text");
    assert!(out_text.contains("[agent-body gateway-distill:"), "missing pointer footer: {out_text}");
    assert!(out_text.contains("full: "), "missing full: path: {out_text}");
    let full_path = ctx
        .metadata
        .get("distill_full_path")
        .and_then(Value::as_str)
        .expect("distill_full_path");
    let saved = fs::read_to_string(full_path).expect("read full log");
    assert!(
        !saved.contains("sk-1234567890abcdefghijklmnop"),
        "full log must be redacted before writing"
    );
    let _ = fs::remove_file(full_path);
}

#[test]
fn w8_rest_error_envelope_aliases_and_csp_header() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let storage = Storage::open(&tmp.path().join("body.db")).expect("storage");
    let start = Instant::now();

    // Error envelope superset + CSP header
    let (st_nf, raw_nf, body_nf) = call_web(&storage, &start, Method::Get, "/api/v1/does-not-exist", "", None);
    assert_eq!(st_nf, StatusCode::NOT_FOUND);
    assert!(raw_nf.contains("Content-Security-Policy:"), "missing CSP header");
    assert_eq!(body_nf["code"].as_u64(), Some(404));
    assert!(body_nf["message"].is_string());
    assert_eq!(body_nf["error"]["code"].as_str(), Some("NOT_FOUND"));
    assert!(body_nf["error"]["message"].is_string());

    // Legacy aliases
    for (method, path, query, body) in [
        (Method::Get, "/api/v1/status", "", None),
        (Method::Get, "/api/v1/env", "", None),
        (Method::Get, "/api/v1/memory/search", "q=test", None),
        (Method::Post, "/api/v1/memory", "", Some(json!({"content": "w8 memory alias", "memory_type": "experience"}))),
        (Method::Get, "/api/v1/asset/search", "q=test", None),
        (Method::Post, "/api/v1/asset/scan", "", Some(json!({"path": tmp.path().to_string_lossy()}))),
    ] {
        let (st, raw, parsed) = call_web(&storage, &start, method, path, query, body);
        assert_eq!(st, StatusCode::OK, "alias {path} failed ({st:?}): {parsed}");
        assert!(raw.contains("Content-Security-Policy:"), "alias {path} missing CSP");
    }
}

#[test]
fn w8_links_audit_detects_bare_relative_broken_markdown_link() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let storage = Arc::new(Storage::open(&tmp.path().join("body.db")).expect("storage"));
    let doc = tmp.path().join("README.md");
    fs::write(&doc, "See [ghost](missing_file.py) for details.\n").expect("write md");

    let engine = LinksEngine::new(storage.clone());
    let _ = engine.refresh_links_for_asset(&doc);
    let links = storage.list_all_links(50).expect("links");
    assert!(
        links.iter().any(|l| l.target_id.ends_with("missing_file.py")),
        "expected refresh_links_for_asset to extract bare relative broken link, got: {:?}",
        links
    );

    let auditor = LinkAuditor::new(storage);
    let report = auditor.audit_links(false).expect("audit");
    assert!(
        report
            .issues
            .iter()
            .any(|i| i.issue_type == "MISSING_ASSET" && i.target.ends_with("missing_file.py")),
        "expected MISSING_ASSET for bare relative broken link, got: {:?}",
        report.issues
    );
}

#[test]
fn w8_role_diff_detects_sop_body_and_placeholder_risk() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let base_dir = tmp.path().join("base");
    let target_dir = tmp.path().join("target");
    init_role_pack_scaffold(&base_dir, "diff-role", Some("Base Role"), false).expect("base");
    init_role_pack_scaffold(&target_dir, "diff-role", Some("Target Role"), false).expect("target");
    fs::create_dir_all(base_dir.join("sops")).expect("base sops");
    fs::create_dir_all(target_dir.join("sops")).expect("target sops");
    fs::write(base_dir.join("sops/main.md"), "# Main\nCheck db health.\n").expect("write base sop");
    fs::write(
        target_dir.join("sops/main.md"),
        "# Main\nCheck db health on {{CUSTOMER_DB_HOST}}.\n",
    )
    .expect("write target sop");

    let diff = diff_role_packs(&base_dir, &target_dir).expect("diff");
    assert!(diff.changed, "diff should report changed=true");
    assert!(
        diff.corpus_modified.iter().any(|k| k.contains("main.md")),
        "expected corpus_modified to include main.md, got: {:?}",
        diff.corpus_modified
    );
    assert!(
        diff.breaking_risks.iter().any(|r| r.contains("CUSTOMER_DB_HOST")),
        "expected breaking_risks to mention CUSTOMER_DB_HOST, got: {:?}",
        diff.breaking_risks
    );
}
