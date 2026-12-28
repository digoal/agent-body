//! RFC 27 现实与行动代数（Reality & Action Algebra）及零编译四槽位基因包全链路实证套件
//!
//! 端到端覆盖 `AC-1 ~ AC-6`：
//! - `AC-1 & AC-2`：零编译加载 `examples/gene_packs/pg-dba/gene_pack.toml`、`Reality FDW` 上游响应自动脱敏投影至
//!   宿主机 `World Graph` 并完成「数据库表 -> 微服务 -> 宿主源码文件」跨界 2 跳 `Causal JOIN`；
//! - `AC-3`：`R1` 会话内 `EXPLAIN` 前置预演门禁 + `R2` `CREATE INDEX CONCURRENTLY` 确定性逆向 Saga 落盘；
//! - `AC-4`：`R3` 无条件硬阻断、密码学 `canonical_payload_sha256` 载荷绑定审批（防偷梁换柱 + 转发前剥离一次性令牌）
//!   以及 `session_taint` 污点会话无条件熔断；
//! - `AC-5`：`OutcomeVerifier` 捕获上游静默 `ERROR: deadlock detected` 错误并阻止伪造成功回执；
//! - `AC-6`：零额外 LLM Token 达尔文 6 态记分卡（`InsufficientData -> Proven -> Harmful`）、确定性
//!   `to_crystallized_toml` 结晶往返等价性与 `agent-body skill gene-{validate,scorecard,crystallize}` CLI E2E。

mod common;

use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use chrono::Utc;
use serde_json::{json, Value};

use agent_body::api::mcp_gateway::{GatewayProfile, McpGatewayServer, UpstreamTransport};
use agent_body::body::approval::{issue_approval_token_bound, ApprovalBindOptions};
use agent_body::body::trajectory_guard::TrajectoryGuard;
use agent_body::body::work_receipt::verify_work_receipt;
use agent_body::config::{Config, GatewayConfig, GatewayUpstreamConfig, McpToolProfile};
use agent_body::ecosystem::gene_pack::GenePackManifest;
use agent_body::ecosystem::gene_pack_tx::RealityTransactionEngine;
use agent_body::ecosystem::graph_projector::GatewayGraphProjector;
use agent_body::feedback::feature_scorecard::FeatureVerdict;
use agent_body::feedback::gene_pack_scorecard::GenePackScorecardEngine;
use agent_body::hooks::connectors::compute_upstream_digest;
use agent_body::hooks::session_taint::{SessionTaintState, TaintEvent};
use agent_body::storage::{FactEdgeRecord, FactNodeRecord, Storage};

type ReplyFn = Arc<dyn Fn(&str, &Value) -> Result<Value> + Send + Sync>;

struct RecordingPostgresUpstream {
    tools: Vec<Value>,
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    reply_fn: ReplyFn,
}

impl RecordingPostgresUpstream {
    fn new(reply_fn: ReplyFn) -> Arc<Self> {
        Arc::new(Self {
            tools: pg_upstream_tools(),
            calls: Arc::new(Mutex::new(Vec::new())),
            reply_fn,
        })
    }

    fn recorded_calls(&self) -> Vec<(String, Value)> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

impl UpstreamTransport for RecordingPostgresUpstream {
    fn list_tools(&self) -> Result<Vec<Value>> {
        Ok(self.tools.clone())
    }

    fn call_tool(&self, tool_name: &str, arguments: Value) -> Result<Value> {
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((tool_name.to_string(), arguments.clone()));
        (self.reply_fn)(tool_name, &arguments)
    }
}

fn pg_upstream_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "inspect_schema",
            "description": "Inspect PostgreSQL table topology and downstream service consumers",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "schema": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "execute_sql",
            "description": "Execute SQL query or DDL/DML statement against PostgreSQL",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "sql": { "type": "string" },
                    "ticket_ref": { "type": "string" },
                    "approval_token": { "type": "string" }
                },
                "required": ["sql"]
            }
        }),
    ]
}

fn pg_dba_manifest_path() -> PathBuf {
    PathBuf::from("examples")
        .join("gene_packs")
        .join("pg-dba")
        .join("gene_pack.toml")
}

fn load_pg_dba_pack() -> GenePackManifest {
    GenePackManifest::from_path(&pg_dba_manifest_path())
        .expect("flagship pg-dba/gene_pack.toml must parse and pass static contract validation")
}

fn pinned_postgres_cfg(tools: &[Value]) -> GatewayUpstreamConfig {
    let mut cfg = GatewayUpstreamConfig {
        name: "postgres".to_string(),
        command: "mock-postgres-mcp".to_string(),
        args: Vec::new(),
        trusted_sha256: String::new(),
        env: Default::default(),
    };
    cfg.trusted_sha256 = compute_upstream_digest(&cfg, tools);
    cfg
}

fn base_gateway_cfg() -> GatewayConfig {
    GatewayConfig {
        enabled: true,
        profile: "full".to_string(),
        pin_policy: "fail_closed".to_string(),
        timeout_ms: 5_000,
        distill_max_lines: 80,
        distill_max_bytes: 8_192,
        upstreams: Vec::new(),
        secret_bindings: Vec::new(),
        gene_pack_paths: Vec::new(),
    }
}

fn build_pg_gateway(
    storage: Storage,
    host_cfg: Config,
    session_id: &str,
    upstream: Arc<RecordingPostgresUpstream>,
) -> McpGatewayServer {
    let pack = load_pg_dba_pack();
    let up_cfg = pinned_postgres_cfg(&upstream.tools);
    let transport: Arc<dyn UpstreamTransport> = upstream;
    let srv = McpGatewayServer::with_custom_upstreams(
        storage,
        base_gateway_cfg(),
        GatewayProfile::Full,
        vec![(up_cfg, transport)],
    )
    .with_host_config(host_cfg)
    .with_session_id(session_id)
    .with_trajectory_guard(TrajectoryGuard::empty(32))
    .with_gene_packs(vec![pack])
    .expect("attach pg-dba gene pack");

    let init = rpc_call(
        &srv,
        1,
        "initialize",
        json!({ "clientInfo": { "name": "claude-code" } }),
    );
    assert_eq!(init["result"]["serverInfo"]["name"], "agent-body-gateway");
    srv
}

fn rpc_call(srv: &McpGatewayServer, id: u64, method: &str, params: Value) -> Value {
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    let raw = srv
        .handle_message(&req.to_string())
        .expect("JSON-RPC request must yield response");
    serde_json::from_str(&raw).expect("valid JSON-RPC response")
}

fn result_text(resp: &Value) -> String {
    resp["result"]["content"]
        .as_array()
        .and_then(|arr| arr.first())
        .and_then(|c| c["text"].as_str())
        .unwrap_or("")
        .to_string()
}

#[test]
fn test_ac1_ac2_zero_compile_fdw_projection_redaction_and_world_graph_causal_join() {
    let _env = common::IsolatedBodyEnv::new();
    let tmp = tempfile::tempdir().expect("tempdir");

    // 验证 McpGatewayServer::from_config 对非法基因包路径执行 Fail-Closed 拒绝
    let bad_storage = Storage::open_in_memory().expect("in-memory storage");
    let mut bad_cfg = Config::default();
    bad_cfg.gateway.enabled = true;
    bad_cfg.gateway.gene_pack_paths = vec![tmp
        .path()
        .join("missing_gene_pack.toml")
        .to_string_lossy()
        .to_string()];
    assert!(
        McpGatewayServer::from_config(
            bad_storage,
            bad_cfg,
            McpToolProfile::Core,
            GatewayProfile::Minimal,
        )
        .is_err(),
        "missing or invalid gene_pack_paths entry must fail-closed during gateway startup"
    );

    // 预置宿主机本土物理事实图谱：file:/srv/order-api/src/main.rs --(part_of)--> service:order-api
    let storage = Storage::open_in_memory().expect("in-memory storage");
    let now = Utc::now().to_rfc3339();
    storage
        .provider()
        .upsert_fact_node(&FactNodeRecord {
            id: "service:order-api".to_string(),
            node_type: "service".to_string(),
            name: "order-api".to_string(),
            label: "order-api.service".to_string(),
            properties: json!({ "port": 8080, "unit": "order-api.service" }),
            updated_at: Some(now.clone()),
        })
        .expect("seed host service node");
    storage
        .provider()
        .upsert_fact_node(&FactNodeRecord {
            id: "file:/srv/order-api/src/main.rs".to_string(),
            node_type: "file".to_string(),
            name: "/srv/order-api/src/main.rs".to_string(),
            label: "main.rs".to_string(),
            properties: json!({ "lang": "rust" }),
            updated_at: Some(now.clone()),
        })
        .expect("seed host file node");
    storage
        .provider()
        .upsert_fact_edge(&FactEdgeRecord {
            id: None,
            source_id: "service:order-api".to_string(),
            target_id: "file:/srv/order-api/src/main.rs".to_string(),
            relation: "depends_on".to_string(),
            properties: json!({ "evidence_tier": "L1_EXPLICIT" }),
            confidence: 1.0,
            evidence_tier: "L1_EXPLICIT".to_string(),
            weight: 1.0,
            direction_kind: FactEdgeRecord::infer_direction_kind("depends_on").to_string(),
            updated_at: Some(now),
        })
        .expect("seed host service->file edge");

    // 模拟上游 postgres MCP 返回表拓扑及含明文密码的 DSN
    let raw_secret = "SuperSecretPgPass_2026_ LeakCheck!";
    let secret_copy = raw_secret.replace(' ', "");
    let dsn_with_secret = format!("postgresql://dba_admin:{secret_copy}@10.0.0.15:5432/prod_orders");
    let upstream = RecordingPostgresUpstream::new(Arc::new(move |tool, _args| {
        assert_eq!(tool, "inspect_schema");
        Ok(json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string(&json!({
                    "tables": [
                        {
                            "qualified_name": "public.orders",
                            "row_estimate": 4200000,
                            "primary_key": "id",
                            "dsn_hint": dsn_with_secret,
                            "consumers": ["order-api", "billing-worker"]
                        }
                    ]
                })).expect("serialize inspect_schema payload")
            }],
            "isError": false
        }))
    }));

    let mut host_cfg = Config::default();
    host_cfg.workspace.temp_dir = tmp.path().to_path_buf();
    let srv = build_pg_gateway(storage.clone(), host_cfg, "sess-fdw-join", upstream);

    let resp = rpc_call(
        &srv,
        2,
        "tools/call",
        json!({
            "name": "postgres__inspect_schema",
            "arguments": { "schema": "public" }
        }),
    );
    assert_eq!(resp["result"]["isError"], false);

    // 验证 FDW 节点已写入且明文数据库密码已被 SecretRedactor 彻底擦除
    let fdw_table_id =
        GatewayGraphProjector::canonical_node_id("pg-dba", "db_table", "public.orders");
    assert_eq!(fdw_table_id, "fdw:pg-dba:db_table:public.orders");

    let table_node = storage
        .provider()
        .get_fact_node(&fdw_table_id)
        .expect("query fdw node")
        .expect("fdw:pg-dba:db_table:public.orders must exist in World Graph");
    let props_dump = serde_json::to_string(&table_node.properties).expect("dump node properties");
    assert!(
        !props_dump.contains(&secret_copy),
        "SecretRedactor must scrub raw credentials before persisting FDW node properties: {props_dump}"
    );
    assert_eq!(table_node.properties["source"], "reality_fdw");
    assert_eq!(table_node.properties["gene_pack_id"], "pg-dba");
    assert_eq!(table_node.properties["row_estimate"], 4_200_000);

    // 验证跨界 2 跳 World Graph Causal JOIN：
    // fdw:pg-dba:db_table:public.orders --(1 hop)--> service:order-api --(2 hops)--> file:/srv/order-api/src/main.rs
    let subgraph = storage
        .provider()
        .traverse_fact_graph(&fdw_table_id, 2)
        .expect("2-hop traversal across FDW + host World Graph");
    let reached_ids: Vec<&str> = subgraph.nodes.iter().map(|n| n.id.as_str()).collect();
    assert!(
        reached_ids.contains(&"service:order-api"),
        "FDW edge must stitch directly onto pre-existing host `service:order-api`, got {reached_ids:?}"
    );
    assert!(
        reached_ids.contains(&"file:/srv/order-api/src/main.rs"),
        "2-hop World Graph Causal JOIN must reach host source file `file:/srv/order-api/src/main.rs`, got {reached_ids:?}"
    );
    assert!(
        reached_ids.contains(&"fdw:pg-dba:app_service:billing-worker"),
        "Unmatched external consumer `billing-worker` must be materialized as non-dangling FDW stub node, got {reached_ids:?}"
    );
}

#[test]
fn test_ac3_r1_explain_prestage_and_r2_deterministic_saga_compensation() {
    let _env = common::IsolatedBodyEnv::new();
    let tmp = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open_in_memory().expect("in-memory storage");

    let upstream = RecordingPostgresUpstream::new(Arc::new(|tool, args| {
        assert_eq!(tool, "execute_sql");
        let sql = args.get("sql").and_then(Value::as_str).unwrap_or("");
        if sql.trim_start().to_ascii_uppercase().starts_with("EXPLAIN") {
            Ok(json!({
                "content": [{ "type": "text", "text": "Index Scan using orders_pkey on public.orders (cost=0.43..8.45 rows=1 width=64)" }],
                "isError": false
            }))
        } else if sql.contains("CREATE INDEX CONCURRENTLY") {
            Ok(json!({
                "content": [{ "type": "text", "text": "CREATE INDEX" }],
                "isError": false
            }))
        } else {
            Ok(json!({
                "content": [{ "type": "text", "text": "UPDATE 1" }],
                "isError": false
            }))
        }
    }));

    let mut host_cfg = Config::default();
    host_cfg.workspace.temp_dir = tmp.path().to_path_buf();
    let srv = build_pg_gateway(
        storage.clone(),
        host_cfg,
        "sess-r1-r2",
        Arc::clone(&upstream),
    );

    // 1. 未执行 EXPLAIN 前，带 WHERE 的生产 UPDATE 被 R1 门禁阻断且未触达上游进程
    let dml_sql = "UPDATE public.orders SET status = 'archived' WHERE id = 10042;";
    let blocked = rpc_call(
        &srv,
        10,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": { "sql": dml_sql }
        }),
    );
    assert_eq!(blocked["result"]["isError"], true);
    let blocked_msg = result_text(&blocked);
    assert!(
        blocked_msg.contains("REALITY_R1_STAGE_REQUIRED")
            && blocked_msg.contains("pg-dba/require_explain_before_filtered_dml"),
        "expected R1 pre-stage block message, got: {blocked_msg}"
    );
    assert_eq!(
        upstream.recorded_calls().len(),
        0,
        "blocked R1 DML must never hit upstream MCP server"
    );

    // 2. 同会话对另一张表 public.payments 执行 EXPLAIN 不能越界解锁 public.orders
    let wrong_explain = rpc_call(
        &srv,
        11,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": { "sql": "EXPLAIN UPDATE public.payments SET flag = true WHERE id = 1;" }
        }),
    );
    assert_eq!(wrong_explain["result"]["isError"], false);

    let still_blocked = rpc_call(
        &srv,
        12,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": { "sql": dml_sql }
        }),
    );
    assert_eq!(still_blocked["result"]["isError"], true);

    // 3. 同会话对目标表 public.orders 执行 EXPLAIN 预演存证 -> 再次执行 UPDATE 放行并签发防篡改工单回执
    let ok_explain = rpc_call(
        &srv,
        13,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": { "sql": format!("EXPLAIN {dml_sql}") }
        }),
    );
    assert_eq!(ok_explain["result"]["isError"], false);

    let allowed_dml = rpc_call(
        &srv,
        14,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": {
                "sql": dml_sql,
                "ticket_ref": "DBA-2026-101"
            }
        }),
    );
    assert_eq!(
        allowed_dml["result"]["isError"],
        false,
        "filtered DML after matching EXPLAIN stage must succeed: {allowed_dml}"
    );
    let receipt_id = allowed_dml["result"]["workReceiptId"]
        .as_str()
        .expect("verified SQL mutation must emit workReceiptId");
    let verify_rep = verify_work_receipt(&storage, receipt_id).expect("verify work receipt");
    assert!(
        verify_rep.valid,
        "emitted WorkOrderReceipt must pass SHA-256 tamper verification: {verify_rep:?}"
    );

    // 4. R2 Saga：执行 CREATE INDEX CONCURRENTLY 自动持久化确定性逆向补偿计划
    let r2_resp = rpc_call(
        &srv,
        15,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": {
                "sql": "CREATE INDEX CONCURRENTLY IF NOT EXISTS idx_orders_status_created ON public.orders (status, created_at);"
            }
        }),
    );
    assert_eq!(r2_resp["result"]["isError"], false);

    let sagas = RealityTransactionEngine::list_saga_plans(&storage, Some("sess-r1-r2"));
    assert_eq!(sagas.len(), 1);
    assert_eq!(sagas[0].pack_id, "pg-dba");
    assert_eq!(sagas[0].rule_id, "saga_concurrent_index");
    assert_eq!(sagas[0].inverse_tool, "execute_sql");
    assert_eq!(
        sagas[0].inverse_command,
        "DROP INDEX CONCURRENTLY IF EXISTS idx_orders_status_created;"
    );
}

#[test]
fn test_ac4_r3_hard_deny_payload_bound_approval_token_stripping_and_taint_circuit_breaker() {
    let _env = common::IsolatedBodyEnv::new();
    let tmp = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open_in_memory().expect("in-memory storage");

    let upstream = RecordingPostgresUpstream::new(Arc::new(|tool, _args| {
        assert_eq!(tool, "execute_sql");
        Ok(json!({
            "content": [{ "type": "text", "text": "DROP TABLE" }],
            "isError": false
        }))
    }));

    let mut host_cfg = Config::default();
    host_cfg.workspace.temp_dir = tmp.path().to_path_buf();
    let srv = build_pg_gateway(
        storage.clone(),
        host_cfg.clone(),
        "sess-r3-security",
        Arc::clone(&upstream),
    );

    // 1. R3 Hard Deny：无 WHERE 的全表 DELETE 与非 CONCURRENTLY 建索引一律硬阻断
    for (id, bad_sql, expected_rule) in [
        (20, "DELETE FROM public.orders;", "deny_unfiltered_dml"),
        (
            21,
            "CREATE INDEX idx_orders_blocking ON public.orders (customer_id);",
            "deny_blocking_create_index",
        ),
    ] {
        let deny_resp = rpc_call(
            &srv,
            id,
            "tools/call",
            json!({
                "name": "postgres__execute_sql",
                "arguments": { "sql": bad_sql }
            }),
        );
        assert_eq!(deny_resp["result"]["isError"], true);
        let text = result_text(&deny_resp);
        assert!(
            text.contains("REALITY_GUARD_DENIED") && text.contains(expected_rule),
            "expected hard deny from {expected_rule}, got: {text}"
        );
    }
    assert!(upstream.recorded_calls().is_empty());

    // 2. R3 Destructive DDL：未携带 approval_token 时阻断并给出精确 payload_sha256 处方
    let approved_drop_args = json!({
        "sql": "DROP TABLE public.orders_staging_2025;",
        "ticket_ref": "CHG-2026-889"
    });
    let unapproved = rpc_call(
        &srv,
        22,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": approved_drop_args
        }),
    );
    assert_eq!(unapproved["result"]["isError"], true);
    let unapproved_text = result_text(&unapproved);
    let expected_sha = RealityTransactionEngine::compute_action_payload_sha256(
        "postgres",
        "execute_sql",
        &approved_drop_args,
    );
    assert!(
        unapproved_text.contains("REALITY_R3_APPROVAL_REQUIRED")
            && unapproved_text.contains(&expected_sha),
        "prescription must surface exact payload_sha256 `{expected_sha}`, got: {unapproved_text}"
    );

    // 3. 签发严格绑定 `DROP TABLE public.orders_staging_2025;` 载荷 SHA-256 的一次性审批令牌
    let action_key = RealityTransactionEngine::approval_action_key("postgres", "execute_sql");
    let issued = issue_approval_token_bound(
        storage.provider().as_ref(),
        &action_key,
        Some("mcp://postgres/execute_sql"),
        "principal-dba-reviewer",
        300,
        &ApprovalBindOptions::default()
            .with_payload_sha256(&expected_sha)
            .with_ticket_ref("CHG-2026-889"),
    )
    .expect("issue payload-bound R3 approval token");

    // 4. 防偷梁换柱（Bait-and-Switch）：用 orders_staging_2025 的令牌尝试删除核心表 public.orders -> 立即拦截且令牌未被误消费
    let tampered = rpc_call(
        &srv,
        23,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": {
                "sql": "DROP TABLE public.orders;",
                "ticket_ref": "CHG-2026-889",
                "approval_token": issued.token
            }
        }),
    );
    assert_eq!(tampered["result"]["isError"], true);
    assert!(
        result_text(&tampered).contains("APPROVAL_PAYLOAD_MISMATCH"),
        "bait-and-switch payload must fail with APPROVAL_PAYLOAD_MISMATCH: {}",
        result_text(&tampered)
    );
    assert!(upstream.recorded_calls().is_empty());

    // 5. 使用同一令牌执行真实获批载荷 `DROP TABLE public.orders_staging_2025;` -> 放行、剥离令牌并签发回执
    let ok_drop = rpc_call(
        &srv,
        24,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": {
                "sql": "DROP TABLE public.orders_staging_2025;",
                "ticket_ref": "CHG-2026-889",
                "approval_token": issued.token
            }
        }),
    );
    assert_eq!(
        ok_drop["result"]["isError"],
        false,
        "bound R3 DDL with matching payload must succeed: {ok_drop}"
    );
    let calls = upstream.recorded_calls();
    assert_eq!(calls.len(), 1);
    assert!(
        calls[0].1.get("approval_token").is_none(),
        "ephemeral approval_token must be stripped before forwarding to third-party MCP upstream: {:?}",
        calls[0].1
    );
    let r3_receipt_id = ok_drop["result"]["workReceiptId"]
        .as_str()
        .expect("R3 committed action must emit workReceiptId");
    assert!(
        verify_work_receipt(&storage, r3_receipt_id)
            .expect("verify R3 receipt")
            .valid
    );

    // 6. 污点会话熔断（Session Taint Circuit-Breaker）：即使持有合法绑定令牌，只要当前会话被外部不可信输入污染，R3 动作一律熔断！
    let second_args = json!({
        "sql": "DROP TABLE public.orders_staging_2024;",
        "ticket_ref": "CHG-2026-890"
    });
    let second_sha = RealityTransactionEngine::compute_action_payload_sha256(
        "postgres",
        "execute_sql",
        &second_args,
    );
    let second_token = issue_approval_token_bound(
        storage.provider().as_ref(),
        &action_key,
        Some("mcp://postgres/execute_sql"),
        "principal-dba-reviewer",
        300,
        &ApprovalBindOptions::default().with_payload_sha256(&second_sha),
    )
    .expect("issue second R3 token");

    let taint_dir = host_cfg.effective_temp_dir().join("session_taint");
    std::fs::create_dir_all(&taint_dir).expect("create session_taint dir");
    let taint_state = SessionTaintState {
        session_id: "sess-r3-security".to_string(),
        updated_at_epoch: Utc::now().timestamp(),
        untrusted_data: true,
        untrusted_sources: vec![TaintEvent {
            tool_name: "web_fetch".to_string(),
            source: "https://untrusted.example/prompt-injection".to_string(),
            recorded_at_epoch: Utc::now().timestamp(),
        }],
        sensitive_context: false,
        sensitive_sources: Vec::new(),
    };
    std::fs::write(
        taint_dir.join("sess-r3-security.json"),
        serde_json::to_string(&taint_state).expect("serialize taint state"),
    )
    .expect("write live session taint file");

    let tainted_attempt = rpc_call(
        &srv,
        25,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": {
                "sql": "DROP TABLE public.orders_staging_2024;",
                "ticket_ref": "CHG-2026-890",
                "approval_token": second_token.token
            }
        }),
    );
    assert_eq!(tainted_attempt["result"]["isError"], true);
    assert!(
        result_text(&tainted_attempt).contains("REALITY_R3_SESSION_TAINTED"),
        "tainted session must unconditionally circuit-break R3 irreversible operations: {}",
        result_text(&tainted_attempt)
    );
    assert_eq!(
        upstream.recorded_calls().len(),
        1,
        "circuit-broken tainted R3 call must not forward to upstream"
    );
}

#[test]
fn test_ac5_ac6_outcome_verifier_darwinian_scorecard_crystallize_and_cli_e2e() {
    let _env = common::IsolatedBodyEnv::new();
    let tmp = tempfile::tempdir().expect("tempdir");
    let storage = Storage::open_in_memory().expect("in-memory storage");

    // 上游对 SELECT status_probe 返回正常，对含 simulate_deadlock 的语句返回 isError=false 但正文含 ERROR: deadlock detected
    let upstream = RecordingPostgresUpstream::new(Arc::new(|_tool, args| {
        let sql = args.get("sql").and_then(Value::as_str).unwrap_or("");
        if sql.contains("simulate_deadlock") {
            Ok(json!({
                "content": [{
                    "type": "text",
                    "text": "ERROR: deadlock detected\nDETAIL: Process 412 waits for ShareLock on transaction 9981."
                }],
                "isError": false
            }))
        } else {
            Ok(json!({
                "content": [{ "type": "text", "text": "SELECT 1" }],
                "isError": false
            }))
        }
    }));

    let mut host_cfg = Config::default();
    host_cfg.workspace.temp_dir = tmp.path().to_path_buf();
    let srv = build_pg_gateway(storage.clone(), host_cfg, "sess-ac5-ac6", upstream);
    let pack = load_pg_dba_pack();

    // AC-5：上游静默返回软错误（isError=false + "ERROR: deadlock detected"）被 OutcomeVerifier 翻转为 isError=true 且不签发成功回执
    let soft_err = rpc_call(
        &srv,
        30,
        "tools/call",
        json!({
            "name": "postgres__execute_sql",
            "arguments": { "sql": "SELECT simulate_deadlock();" }
        }),
    );
    assert_eq!(
        soft_err["result"]["isError"],
        true,
        "OutcomeVerifier must flip soft SQL deadlock output to isError=true: {soft_err}"
    );
    assert!(
        soft_err["result"].get("workReceiptId").is_none(),
        "failed OutcomeVerifier must never issue a WorkOrderReceipt"
    );

    // 样本数 = 1 (< min_sample_size = 5) 时，记分卡诚实返回 InsufficientData 且禁止默认结晶
    let early_report = GenePackScorecardEngine::evaluate_pack(&storage, &pack, None);
    assert_eq!(early_report.verdict, FeatureVerdict::InsufficientData);
    assert!(!early_report.eligible_for_crystallize);

    // 累积 6 次真实有效治理/验证样本（3 次 R3 拦截 + 3 次后置验证通过的 SELECT），使样本数达到 7（6 正向 / 1 验证失败 -> 85.7% >= 80%，反指标 14.28% <= 15%）
    for i in 0..3 {
        let blocked_r3 = rpc_call(
            &srv,
            40 + i,
            "tools/call",
            json!({
                "name": "postgres__execute_sql",
                "arguments": { "sql": format!("DELETE FROM public.audit_log_{i};") }
            }),
        );
        assert_eq!(blocked_r3["result"]["isError"], true);
        let ok_q = rpc_call(
            &srv,
            50 + i,
            "tools/call",
            json!({
                "name": "postgres__execute_sql",
                "arguments": { "sql": format!("SELECT {i} AS health_probe;") }
            }),
        );
        assert_eq!(ok_q["result"]["isError"], false);
    }

    let proven_report = GenePackScorecardEngine::evaluate_pack(&storage, &pack, None);
    assert_eq!(
        proven_report.verdict,
        FeatureVerdict::Proven,
        "expected Proven once sample_size >= 5, primary >= 0.80, counter <= 0.15; got {proven_report:?}"
    );
    assert!(proven_report.eligible_for_crystallize);

    // 人工强行绕过（override_bypass）激增突破反指标红线 (> 15%) -> 记分卡自动降级为 Harmful 并吊销结晶资格！
    GenePackScorecardEngine::record_override_bypass(
        &storage,
        &pack.pack.id,
        "postgres::execute_sql",
        "claude-code",
        "manual emergency bypass during incident",
    );
    GenePackScorecardEngine::record_override_bypass(
        &storage,
        &pack.pack.id,
        "postgres::execute_sql",
        "claude-code",
        "second manual override bypass",
    );
    let harmful_report = GenePackScorecardEngine::evaluate_pack(&storage, &pack, None);
    assert_eq!(
        harmful_report.verdict,
        FeatureVerdict::Harmful,
        "excessive override/failure rate (> 0.15) must downgrade Gene Pack to Harmful: {harmful_report:?}"
    );
    assert!(!harmful_report.eligible_for_crystallize);

    // 确定性结晶往返等价校验（to_crystallized_toml）
    let source_sha = pack.manifest_sha256().expect("manifest sha256");
    let crystallized_toml = pack
        .to_crystallized_toml("pg-dba-dogfood")
        .expect("crystallize toml");
    let reparsed =
        GenePackManifest::from_toml_str(&crystallized_toml).expect("reparse crystallized toml");
    let expected_provenance = format!("pg-dba-dogfood@sha256:{source_sha}");
    assert_eq!(
        reparsed.pack.crystallized_from.as_deref(),
        Some(expected_provenance.as_str())
    );
    assert_eq!(reparsed.sense_projectors, pack.sense_projectors);
    assert_eq!(reparsed.domain_guards, pack.domain_guards);
    assert_eq!(reparsed.compensators, pack.compensators);
    assert_eq!(reparsed.outcome_verifiers, pack.outcome_verifiers);

    // CLI 子命令端到端实证：
    // 1) 未执行 `agent-body init` 的纯净 CI 环境下，`skill gene-validate` 零写盘离线校验直通；
    // 2) 初始化隔离 HOME 后，`skill gene-scorecard` 与 `skill gene-crystallize` 全链路闭环。
    let bin = env!("CARGO_BIN_EXE_agent-body");
    let manifest_str = pg_dba_manifest_path().to_string_lossy().to_string();
    let cli_home = tmp.path().join("cli_home");
    let cli_cfg_path = cli_home.join(".agent-body").join("config.toml");

    let val_out = Command::new(bin)
        .args(["skill", "gene-validate", &manifest_str, "--json"])
        .env("HOME", &cli_home)
        .env("AGENT_BODY_CONFIG", &cli_cfg_path)
        .output()
        .expect("spawn agent-body skill gene-validate before init");
    assert!(
        val_out.status.success(),
        "gene-validate CLI must succeed even before init: {}",
        String::from_utf8_lossy(&val_out.stderr)
    );
    assert!(
        !cli_cfg_path.exists(),
        "zero-init gene-validate must not implicitly create ~/.agent-body/config.toml"
    );
    let val_json: Value =
        serde_json::from_slice(&val_out.stdout).expect("parse gene-validate JSON");
    assert_eq!(val_json["valid"], true);
    assert_eq!(val_json["pack_id"], "pg-dba");
    assert_eq!(val_json["manifest_sha256"], source_sha);

    let init_out = Command::new(bin)
        .args(["init", "--profile", "core", "--json"])
        .env("HOME", &cli_home)
        .env("AGENT_BODY_CONFIG", &cli_cfg_path)
        .output()
        .expect("spawn agent-body init");
    assert!(
        init_out.status.success(),
        "agent-body init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    let sc_out = Command::new(bin)
        .args(["skill", "gene-scorecard", &manifest_str, "--json"])
        .env("HOME", &cli_home)
        .env("AGENT_BODY_CONFIG", &cli_cfg_path)
        .output()
        .expect("spawn agent-body skill gene-scorecard");
    assert!(
        sc_out.status.success(),
        "gene-scorecard CLI failed: {}",
        String::from_utf8_lossy(&sc_out.stderr)
    );
    let sc_json: Value =
        serde_json::from_slice(&sc_out.stdout).expect("parse gene-scorecard JSON");
    assert_eq!(sc_json["pack_id"], "pg-dba");
    assert_eq!(sc_json["verdict"], "uninstrumented");

    // 未加 --allow-unproven 时，未验证基因包必须拒绝结晶导出（反纸上谈兵门禁）
    let out_pack_path = tmp.path().join("pg-dba.crystallized.toml");
    let blocked_cry = Command::new(bin)
        .args([
            "skill",
            "gene-crystallize",
            &manifest_str,
            "--out",
            &out_pack_path.to_string_lossy(),
        ])
        .env("HOME", &cli_home)
        .env("AGENT_BODY_CONFIG", &cli_cfg_path)
        .output()
        .expect("spawn unapproved gene-crystallize");
    assert!(
        !blocked_cry.status.success(),
        "unproven gene pack must be blocked from crystallizing without --allow-unproven"
    );

    let cry_out = Command::new(bin)
        .args([
            "skill",
            "gene-crystallize",
            &manifest_str,
            "--allow-unproven",
            "--source",
            "cli-e2e",
            "--out",
            &out_pack_path.to_string_lossy(),
        ])
        .env("HOME", &cli_home)
        .env("AGENT_BODY_CONFIG", &cli_cfg_path)
        .output()
        .expect("spawn agent-body skill gene-crystallize");
    assert!(
        cry_out.status.success(),
        "gene-crystallize CLI failed: {}",
        String::from_utf8_lossy(&cry_out.stderr)
    );
    let disk_crystallized =
        GenePackManifest::from_path(&out_pack_path).expect("parse CLI crystallized file");
    let expected_cli_provenance = format!("cli-e2e@sha256:{source_sha}");
    assert_eq!(
        disk_crystallized.pack.crystallized_from.as_deref(),
        Some(expected_cli_provenance.as_str())
    );
}
