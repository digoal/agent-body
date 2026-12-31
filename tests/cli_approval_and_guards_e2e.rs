//! 真实二进制 CLI 黑盒 E2E：`approval-decide` SoD 全生命周期 + `budget_guard` 累计阈值 + `token_guard` 触发
//!
//! 说明：宿主机 `shell_guard` 在线硬阻断 Agent 直接执行 `body approval-decide`，
//! 本套件通过隔离 `TempDir` 与独立 `config.toml`/`DB` 实跑真实二进制，验证生产逻辑与安全边界。

use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use tempfile::TempDir;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_agent-body")
}

struct IsolatedEnv {
    _tmp: TempDir,
    home: std::path::PathBuf,
    ws: std::path::PathBuf,
    cfg: std::path::PathBuf,
    db: std::path::PathBuf,
    tmp_dir: std::path::PathBuf,
}

impl IsolatedEnv {
    fn new(budget_max_tool_calls: usize) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().join("home");
        let ws = tmp.path().join("ws");
        let data_dir = home.join(".agent-body");
        let tmp_dir = tmp.path().join("runtime_tmp");
        std::fs::create_dir_all(&data_dir).expect("mkdir data_dir");
        std::fs::create_dir_all(&ws).expect("mkdir ws");
        std::fs::create_dir_all(&tmp_dir).expect("mkdir runtime_tmp");
        let db = data_dir.join("agent_body.db");
        let cfg = data_dir.join("config.toml");
        let cfg_text = format!(
            r#"
db_path = "{db}"

[workspace]
temp_dir = "{tmp_dir}"

[runtime]
budget_guard_enabled = true
budget_max_tool_calls = {budget_max_tool_calls}
budget_max_consecutive_failures = 5
token_guard_enabled = true
token_guard_max_full_read_lines = 600
token_guard_auto_slice_lines = 250
"#,
            db = db.display(),
            tmp_dir = tmp_dir.display(),
            budget_max_tool_calls = budget_max_tool_calls,
        );
        std::fs::write(&cfg, cfg_text).expect("write config.toml");
        let env = Self {
            _tmp: tmp,
            home,
            ws,
            cfg,
            db,
            tmp_dir,
        };
        let init_out = env.run_cli(&[
            "--config",
            &env.cfg.to_string_lossy(),
            "init",
            "--profile",
            "core",
        ]);
        assert!(
            init_out.status.success(),
            "isolated init failed: stdout={} stderr={}",
            String::from_utf8_lossy(&init_out.stdout),
            String::from_utf8_lossy(&init_out.stderr)
        );
        // `init` may overwrite defaults; restore the exact test config.toml afterwards.
        let cfg_text = format!(
            r#"
db_path = "{db}"

[workspace]
temp_dir = "{tmp_dir}"

[runtime]
budget_guard_enabled = true
budget_max_tool_calls = {budget_max_tool_calls}
budget_max_consecutive_failures = 5
token_guard_enabled = true
token_guard_max_full_read_lines = 600
token_guard_auto_slice_lines = 250
"#,
            db = env.db.display(),
            tmp_dir = env.tmp_dir.display(),
            budget_max_tool_calls = budget_max_tool_calls,
        );
        std::fs::write(&env.cfg, cfg_text).expect("rewrite config.toml");
        env
    }

    fn run_cli(&self, args: &[&str]) -> Output {
        Command::new(bin_path())
            .env("HOME", &self.home)
            .env("AGENT_BODY_CONFIG", &self.cfg)
            .env("AGENT_BODY_DB_PATH", &self.db)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("TMPDIR", &self.tmp_dir)
            .current_dir(&self.ws)
            .args(args)
            .output()
            .expect("run agent-body cli")
    }

    fn run_bridge(&self, event: &str, client: &str, payload: &Value) -> Value {
        let mut child = Command::new(bin_path())
            .env("HOME", &self.home)
            .env("AGENT_BODY_CONFIG", &self.cfg)
            .env("AGENT_BODY_DB_PATH", &self.db)
            .env("XDG_CONFIG_HOME", self.home.join(".config"))
            .env("XDG_DATA_HOME", self.home.join(".local/share"))
            .env("TMPDIR", &self.tmp_dir)
            .current_dir(&self.ws)
            .args(["hooks", "bridge", event, "--client", client])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hooks bridge");
        {
            let stdin = child.stdin.as_mut().expect("stdin");
            writeln!(
                stdin,
                "{}",
                serde_json::to_string(payload).expect("serialize payload")
            )
            .expect("write stdin");
        }
        let out = child.wait_with_output().expect("wait bridge");
        assert!(
            out.status.success(),
            "hooks bridge {event} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "invalid bridge json for {event}: {e}; raw={}",
                String::from_utf8_lossy(&out.stdout)
            )
        })
    }
}

fn parse_json_stdout(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid json stdout: {e}; stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    })
}

fn write_lines(path: &Path, count: usize) {
    let body: String = (1..=count)
        .map(|i| format!("let line_{i} = {i};\n"))
        .collect();
    std::fs::write(path, body).expect("write fixture file");
}

#[test]
fn cli_approval_decide_full_lifecycle_and_sod() {
    let env = IsolatedEnv::new(200);
    let cfg_str = env.cfg.to_string_lossy().to_string();

    // 1. 提交审批请求
    let req_out = env.run_cli(&[
        "--config",
        &cfg_str,
        "body",
        "approval-request",
        "--action",
        "deploy.prod",
        "--target",
        "svc-billing",
        "--requested-by",
        "worker-a",
        "--reason",
        "real binary e2e",
        "--ttl-secs",
        "300",
        "--json",
    ]);
    assert!(
        req_out.status.success(),
        "approval-request failed: {}",
        String::from_utf8_lossy(&req_out.stderr)
    );
    let req_json = parse_json_stdout(&req_out);
    let req_id = req_json["request_id"]
        .as_str()
        .expect("request_id present")
        .to_string();
    assert!(!req_id.is_empty());

    // 2. 查询待审批列表
    let pending_out = env.run_cli(&["--config", &cfg_str, "body", "approval-pending", "--json"]);
    assert!(pending_out.status.success());
    let pending_json = parse_json_stdout(&pending_out);
    assert_eq!(pending_json["count"].as_u64(), Some(1));
    assert_eq!(
        pending_json["requests"][0]["request_id"].as_str(),
        Some(req_id.as_str())
    );

    // 3. SoD：cli-agent 自批必须拒绝
    let self_cli_out = env.run_cli(&[
        "--config",
        &cfg_str,
        "body",
        "approval-decide",
        "--request-id",
        &req_id,
        "--decision",
        "approved",
        "--decided-by",
        "cli-agent",
        "--json",
    ]);
    assert!(
        !self_cli_out.status.success(),
        "cli-agent self-approval must be rejected by SoD"
    );

    // 4. 空 decided-by 必须拒绝
    let blank_actor_out = env.run_cli(&[
        "--config",
        &cfg_str,
        "body",
        "approval-decide",
        "--request-id",
        &req_id,
        "--decision",
        "approved",
        "--decided-by",
        "   ",
        "--json",
    ]);
    assert!(
        !blank_actor_out.status.success(),
        "blank decided-by must be rejected"
    );

    // 5. SoD：申请人 worker-a 自批自身请求必须拒绝
    let same_actor_out = env.run_cli(&[
        "--config",
        &cfg_str,
        "body",
        "approval-decide",
        "--request-id",
        &req_id,
        "--decision",
        "approved",
        "--decided-by",
        "worker-a",
        "--json",
    ]);
    assert!(
        !same_actor_out.status.success(),
        "requester self-approval must be rejected by SoD"
    );

    // 6. 人工审批人 sec-lead 放行成功
    let approve_out = env.run_cli(&[
        "--config",
        &cfg_str,
        "body",
        "approval-decide",
        "--request-id",
        &req_id,
        "--decision",
        "approved",
        "--decided-by",
        "sec-lead",
        "--note",
        "verified",
        "--json",
    ]);
    assert!(
        approve_out.status.success(),
        "human approval failed: stdout={} stderr={}",
        String::from_utf8_lossy(&approve_out.stdout),
        String::from_utf8_lossy(&approve_out.stderr)
    );
    let approve_json = parse_json_stdout(&approve_out);
    assert_eq!(approve_json["status"].as_str(), Some("approved"));
    assert_eq!(approve_json["decided_by"].as_str(), Some("sec-lead"));

    // 7. 重复裁决同一 request_id 必须拒绝
    let dup_out = env.run_cli(&[
        "--config",
        &cfg_str,
        "body",
        "approval-decide",
        "--request-id",
        &req_id,
        "--decision",
        "approved",
        "--decided-by",
        "sec-lead-2",
        "--json",
    ]);
    assert!(
        !dup_out.status.success(),
        "re-deciding already approved request must fail"
    );

    // 8. 待审批队列清零
    let after_out = env.run_cli(&["--config", &cfg_str, "body", "approval-pending", "--json"]);
    assert!(after_out.status.success());
    let after_json = parse_json_stdout(&after_out);
    assert_eq!(after_json["count"].as_u64(), Some(0));
}

#[test]
fn cli_hooks_bridge_budget_guard_cumulative_warn_and_ask() {
    let env = IsolatedEnv::new(5);
    let sid = "sess-budget-cli-e2e";
    let read_target = env.ws.join("small.rs");
    write_lines(&read_target, 20);

    let pre_payload = json!({
        "session_id": sid,
        "conversationId": sid,
        "tool_name": "Read",
        "tool_input": { "file_path": read_target.to_string_lossy() }
    });
    let post_payload = json!({
        "session_id": sid,
        "conversationId": sid,
        "tool_name": "Read",
        "tool_input": { "file_path": read_target.to_string_lossy() },
        "tool_response": { "content": "ok" }
    });

    // Calls 1..=3 (20%/40%/60%): no budget alert (Claude silent allow returns `{}` or `permissionDecision: "allow"`)
    // Use distinct files per call so ReadLedger duplicate-read protection does not interfere with budget_guard.
    for i in 1..=3 {
        let f = env.ws.join(format!("small_{i}.rs"));
        write_lines(&f, 20);
        let pre_p = json!({
            "session_id": sid,
            "conversationId": sid,
            "tool_name": "Read",
            "tool_input": { "file_path": f.to_string_lossy() }
        });
        let post_p = json!({
            "session_id": sid,
            "conversationId": sid,
            "tool_name": "Read",
            "tool_input": { "file_path": f.to_string_lossy() },
            "tool_response": { "content": "ok" }
        });
        let pre = env.run_bridge("pre_tool", "claude", &pre_p);
        let dec = pre["hookSpecificOutput"]["permissionDecision"].as_str();
        assert!(
            dec.is_none() || dec == Some("allow"),
            "call {i} pre_tool should allow (got {pre})"
        );
        let post = env.run_bridge("post_tool", "claude", &post_p);
        let post_str = post.to_string();
        assert!(
            !post_str.contains("[agent-body 预算护栏]"),
            "call {i} should not emit budget warning yet: {post_str}"
        );
    }

    // Call 4 (80%): pre_tool allows; Claude post_tool pops rx_cache immediately into `additionalContext`
    let f4 = env.ws.join("small_4.rs");
    write_lines(&f4, 20);
    let pre4_p = json!({
        "session_id": sid,
        "conversationId": sid,
        "tool_name": "Read",
        "tool_input": { "file_path": f4.to_string_lossy() }
    });
    let post4_p = json!({
        "session_id": sid,
        "conversationId": sid,
        "tool_name": "Read",
        "tool_input": { "file_path": f4.to_string_lossy() },
        "tool_response": { "content": "ok" }
    });
    let pre4 = env.run_bridge("pre_tool", "claude", &pre4_p);
    let dec4 = pre4["hookSpecificOutput"]["permissionDecision"].as_str();
    assert!(
        dec4.is_none() || dec4 == Some("allow"),
        "call 4 pre_tool should allow (got {pre4})"
    );
    let post4 = env.run_bridge("post_tool", "claude", &post4_p);
    assert!(
        post4["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .is_some_and(|s| s.contains("[agent-body 预算护栏]")),
        "call 4 (80%) must emit budget guard warning in post_tool additionalContext: {post4}"
    );

    // Call 5 (100%): post_tool crosses 5/5 -> next pre_tool escalates to `ask`
    env.run_bridge("post_tool", "claude", &post_payload);
    let pre5 = env.run_bridge("pre_tool", "claude", &pre_payload);
    assert_eq!(
        pre5["hookSpecificOutput"]["permissionDecision"].as_str(),
        Some("ask"),
        "call 5 (100%) must escalate to ask: {pre5}"
    );
    assert!(
        pre5["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .is_some_and(|s| s.contains("[agent-body 预算护栏]")),
        "ask reason must contain budget guard prefix: {pre5}"
    );
}

#[test]
fn cli_hooks_bridge_token_guard_real_binary_trigger() {
    let env = IsolatedEnv::new(200);
    let large_file = env.ws.join("large_fixture.rs");
    write_lines(&large_file, 900);

    // 1. 大文件 (>600 行) 无切片读取 -> 触发自动首屏切片 overwrite
    let slice_res = env.run_bridge(
        "pre_tool",
        "claude",
        &json!({
            "session_id": "sess-token-guard-e2e",
            "tool_name": "Read",
            "tool_input": { "file_path": large_file.to_string_lossy() }
        }),
    );
    assert_eq!(
        slice_res["hookSpecificOutput"]["permissionDecision"].as_str(),
        Some("allow"),
        "large read should be allowed with slice overwrite: {slice_res}"
    );
    let updated = &slice_res["hookSpecificOutput"]["updatedInput"];
    assert_eq!(updated["offset"].as_u64(), Some(1), "expected offset=1: {slice_res}");
    assert_eq!(updated["limit"].as_u64(), Some(250), "expected limit=250: {slice_res}");

    // 2. 噪音目录 node_modules 读取 -> 触发 token_guard 硬阻断
    let nm_dir = env.ws.join("node_modules");
    std::fs::create_dir_all(&nm_dir).expect("mkdir node_modules");
    let nm_file = nm_dir.join("index.js");
    std::fs::write(&nm_file, "module.exports = {};\n").expect("write node_modules/index.js");
    let deny_res = env.run_bridge(
        "pre_tool",
        "claude",
        &json!({
            "session_id": "sess-token-guard-e2e",
            "tool_name": "Read",
            "tool_input": { "file_path": nm_file.to_string_lossy() }
        }),
    );
    assert_eq!(
        deny_res["hookSpecificOutput"]["permissionDecision"].as_str(),
        Some("deny"),
        "node_modules read must be denied by token_guard: {deny_res}"
    );
    assert!(
        deny_res["hookSpecificOutput"]["permissionDecisionReason"]
            .as_str()
            .is_some_and(|s| s.contains("[agent-body")),
        "deny reason must carry [agent-body prefix: {deny_res}"
    );
}
