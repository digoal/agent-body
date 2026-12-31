//! Wave 5 — R5: MCP digital employee surface, `body_state` deprecation clarity,
//! and required parameter validation E2E tests.

use agent_body::api::mcp::McpServer;
use agent_body::api::mcp_schemas::{is_body_state_domain_tool, tool_schemas_for_profile};
use agent_body::body::employee_identity::{
    register_employee, transition_employee_lifecycle, EmployeeLifecycle, RegisterEmployeeInput,
};
use agent_body::body::employee_lease::{grant_autonomy_lease, GrantLeaseInput};
use agent_body::config::McpToolProfile;
use agent_body::storage::Storage;
use serde_json::{json, Value};

fn call_tool(server: &McpServer, id: u64, name: &str, args: Value) -> (bool, String, Value) {
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": { "name": name, "arguments": args }
    });
    let raw = server
        .handle_message(&req.to_string())
        .expect("handle_message should return response");
    let val: Value = serde_json::from_str(&raw).expect("valid json-rpc response");
    let is_err = val["result"]["isError"].as_bool().unwrap_or(true);
    let text = val["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (is_err, text, val)
}

fn setup_active_employee(storage: &Storage) -> String {
    let profile = register_employee(
        storage,
        &RegisterEmployeeInput {
            badge: Some("EMP-MCP-01".to_string()),
            display_name: "MCP Test Digital Employee".to_string(),
            tenant: "default".to_string(),
            role_family: "ops".to_string(),
            owner: Some("qa@example.com".to_string()),
            ..Default::default()
        },
    )
    .expect("register_employee");
    transition_employee_lifecycle(
        storage,
        &profile.deid,
        EmployeeLifecycle::Active,
        Some("mcp e2e active"),
        Some("admin"),
        None,
    )
    .expect("transition_employee_lifecycle");
    grant_autonomy_lease(
        storage,
        &profile.deid,
        GrantLeaseInput {
            tier: "L2_SUPERVISED".to_string(),
            ttl_secs: 3600,
            scope_note: Some("mcp e2e lease".to_string()),
            granted_by: Some("admin".to_string()),
            ticket: Some("CHG-MCP-1".to_string()),
        },
    )
    .expect("grant_autonomy_lease");
    profile.deid
}

#[test]
fn test_mcp_digital_employee_and_governance_actions_e2e() {
    let dir = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open(&dir.path().join("body.db")).expect("open temp db");
    let deid = setup_active_employee(&storage);
    let delivered_file = dir.path().join("shift_output.txt");
    std::fs::write(&delivered_file, b"verified shift artifact").expect("write deliverable");

    let ops_server = McpServer::with_profile(storage.clone(), McpToolProfile::Ops);
    let dev_server = McpServer::with_profile(storage, McpToolProfile::Dev);

    // 1. emp_card via body_handoff (ops & dev)
    for (req_id, srv) in [(1, &ops_server), (2, &dev_server)] {
        let (is_err, text, _) = call_tool(
            srv,
            req_id,
            "body_handoff",
            json!({"action": "emp_card", "employee_id": deid}),
        );
        assert!(!is_err, "emp_card failed: {text}");
        let card: Value = serde_json::from_str(&text).expect("card json");
        assert_eq!(card["deid"], deid);
        assert_eq!(card["autonomy_level"], "L2_SUPERVISED");
    }

    // 2. shift_dispatch -> shift_complete roundtrip via body_handoff (ops)
    let (d_err, d_text, _) = call_tool(
        &ops_server,
        3,
        "body_handoff",
        json!({
            "action": "shift_dispatch",
            "employee_id": deid,
            "task_id": "task-mcp-shift-1",
            "ticket_ref": "INC-900",
            "summary": "Check nightly backup status",
            "ttl_secs": 300
        }),
    );
    assert!(!d_err, "shift_dispatch failed: {d_text}");
    let dispatched: Value = serde_json::from_str(&d_text).expect("dispatch json");
    let fencing_token = dispatched["fencing_token"]
        .as_u64()
        .expect("fencing_token");
    assert!(fencing_token >= 1);

    let (c_err, c_text, _) = call_tool(
        &ops_server,
        4,
        "body_handoff",
        json!({
            "action": "shift_complete",
            "employee_id": deid,
            "task_id": "task-mcp-shift-1",
            "fencing_token": fencing_token,
            "modified_files": [delivered_file.to_string_lossy()],
            "summary": "Backup healthy"
        }),
    );
    assert!(!c_err, "shift_complete failed: {c_text}");
    let completed: Value = serde_json::from_str(&c_text).expect("complete json");
    assert_eq!(completed["task_id"], "task-mcp-shift-1");
    assert_eq!(completed["verification"]["valid"], true);

    // 3. role_list, role_recall, issue_candidates via body_governance (ops & dev)
    let (rl_err, rl_text, _) = call_tool(
        &ops_server,
        5,
        "body_governance",
        json!({"action": "role_list"}),
    );
    assert!(!rl_err, "role_list failed: {rl_text}");
    let rl_json: Value = serde_json::from_str(&rl_text).expect("role_list json");
    assert!(rl_json.is_object(), "expected projection object: {rl_text}");

    let (rr_err, rr_text, _) = call_tool(
        &dev_server,
        6,
        "body_governance",
        json!({"action": "role_recall", "target": "demo-role", "query": "backup", "limit": 5}),
    );
    assert!(!rr_err, "role_recall failed: {rr_text}");
    let rr_json: Value = serde_json::from_str(&rr_text).expect("role_recall json");
    assert_eq!(rr_json["role_id"], "demo-role");

    let (ic_err, ic_text, _) = call_tool(
        &dev_server,
        7,
        "body_governance",
        json!({"action": "issue_candidates", "window": "7d", "limit": 10}),
    );
    assert!(!ic_err, "issue_candidates failed: {ic_text}");
    let ic_json: Value = serde_json::from_str(&ic_text).expect("issue_candidates json");
    assert!(ic_json.get("action_counts").is_some());
    assert!(ic_json.get("candidates").is_some());
}

#[test]
fn test_required_param_validation_and_deprecation_meta() {
    let dir = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open(&dir.path().join("body.db")).expect("open temp db");
    let ops_server = McpServer::with_profile(storage, McpToolProfile::Ops);

    // body_memory_search({}) -> isError: true
    let (ms_err, ms_text, _) = call_tool(&ops_server, 10, "body_memory_search", json!({}));
    assert!(ms_err, "body_memory_search({{}}) must error");
    assert!(
        ms_text.contains("缺少必填参数 query"),
        "expected missing query message, got: {ms_text}"
    );

    // body_memory_search({"query": "   "}) -> isError: true
    let (msb_err, msb_text, _) =
        call_tool(&ops_server, 11, "body_memory_search", json!({"query": "   "}));
    assert!(msb_err, "blank query must error");
    assert!(
        msb_text.contains("缺少必填参数 query"),
        "expected missing query message, got: {msb_text}"
    );

    // body_state({}) -> isError: true
    let (bs_err, bs_text, _) = call_tool(&ops_server, 12, "body_state", json!({}));
    assert!(bs_err, "body_state({{}}) must error");
    assert!(
        bs_text.contains("缺少必填参数 action"),
        "expected missing action message, got: {bs_text}"
    );

    // body_state _meta in ops has core_profile_retained == true
    let (ok_err, ok_text, ok_val) =
        call_tool(&ops_server, 13, "body_state", json!({"action": "manifest"}));
    assert!(!ok_err, "body_state manifest failed: {ok_text}");
    assert_eq!(ok_val["result"]["_meta"]["deprecated"], true);
    assert_eq!(ok_val["result"]["_meta"]["core_profile_retained"], true);
    assert_eq!(
        ok_val["result"]["_meta"]["replacement_tool"],
        "body_ops_state"
    );

    // core profile < 4096 B, dev/ops domain tools <= 4075 B
    let core_tools = tool_schemas_for_profile(McpToolProfile::Core);
    let core_bytes = serde_json::to_string(&core_tools).expect("core json").len();
    assert!(
        core_bytes < 4096,
        "core profile exceeded 4096 B: {core_bytes}"
    );
    for profile in [McpToolProfile::Dev, McpToolProfile::Ops] {
        for tool in tool_schemas_for_profile(profile) {
            let name = tool["name"].as_str().unwrap_or("");
            if is_body_state_domain_tool(name) {
                let bytes = serde_json::to_string(&tool).expect("tool json").len();
                assert!(
                    bytes <= 4075,
                    "domain tool {name} in {:?} exceeded 4075 B: {bytes}",
                    profile
                );
            }
        }
    }
}
