//! 确定性零 LLM Token 故障分类器 (`failure_taxonomy`) — Wave 4
//!
//! - 纯 O(1) 规则映射，零外部依赖、零额外 LLM Token；
//! - 复用 `hook_telemetry` 流 (`kind = "failure_taxonomy"`, `action_kind = <class>`, `outcome = "classified"`)；
//! - 严禁持久化原始报错文本、凭据明文或工具载荷，仅记录稳定枚举类别与安全规范化错误码。

use std::collections::BTreeMap;

use agent_body_sdk::KernelEventRecord;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::hooks::telemetry_sink::{
    record_hook_telemetry_best_effort, record_hook_telemetry_with_storage_best_effort,
    HookTelemetryEvent,
};
use crate::storage::Storage;

pub const TELEMETRY_KIND_FAILURE_TAXONOMY: &str = "failure_taxonomy";
const MAX_SAFE_CODE_LEN: usize = 48;

/// 9 类稳定故障枚举（Wave 4 规范）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    EnvContract,
    PermissionPolicy,
    SchemaArgMismatch,
    ResourceConflict,
    TransientIoNet,
    LoopDegeneration,
    TaintSecurity,
    VerificationFail,
    Other,
}

impl FailureClass {
    pub const ALL: [FailureClass; 9] = [
        Self::EnvContract,
        Self::PermissionPolicy,
        Self::SchemaArgMismatch,
        Self::ResourceConflict,
        Self::TransientIoNet,
        Self::LoopDegeneration,
        Self::TaintSecurity,
        Self::VerificationFail,
        Self::Other,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::EnvContract => "env_contract",
            Self::PermissionPolicy => "permission_policy",
            Self::SchemaArgMismatch => "schema_arg_mismatch",
            Self::ResourceConflict => "resource_conflict",
            Self::TransientIoNet => "transient_io_net",
            Self::LoopDegeneration => "loop_degeneration",
            Self::TaintSecurity => "taint_security",
            Self::VerificationFail => "verification_fail",
            Self::Other => "other",
        }
    }

    pub fn parse_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "env_contract" => Some(Self::EnvContract),
            "permission_policy" => Some(Self::PermissionPolicy),
            "schema_arg_mismatch" => Some(Self::SchemaArgMismatch),
            "resource_conflict" => Some(Self::ResourceConflict),
            "transient_io_net" => Some(Self::TransientIoNet),
            "loop_degeneration" => Some(Self::LoopDegeneration),
            "taint_security" => Some(Self::TaintSecurity),
            "verification_fail" => Some(Self::VerificationFail),
            "other" => Some(Self::Other),
            _ => None,
        }
    }
}

fn contains_any(haystack: &str, needles: &[&str]) -> bool {
    needles.iter().any(|n| haystack.contains(n))
}

fn sanitize_error_code(error_code: Option<&str>) -> Option<String> {
    let raw = error_code?.trim();
    if raw.is_empty() {
        return None;
    }
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .take(MAX_SAFE_CODE_LEN)
        .collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

/// O(1)、确定性、零 LLM 故障分类（对空输入安全降级为 `FailureClass::Other`）
pub fn classify_failure(
    tool_name: &str,
    error_code: Option<&str>,
    error_msg: &str,
) -> FailureClass {
    let code = error_code.unwrap_or("").trim().to_ascii_lowercase();
    let tool = tool_name.trim().to_ascii_lowercase();
    let msg = error_msg.trim().to_ascii_lowercase();

    if code.is_empty() && tool.is_empty() && msg.is_empty() {
        return FailureClass::Other;
    }

    let combined = format!("{code}\n{tool}\n{msg}");

    // 1. Taint / Security guardrails
    if contains_any(
        &combined,
        &[
            "taint",
            "camel",
            "ifc_",
            "ifc ",
            "secret leak",
            "credential leak",
            "prompt injection",
            "prompt_injection",
            "exfiltrat",
            "shell_guard",
            "dangerous command",
            "sandbox escape",
            "security violation",
            "ssrf",
            "path traversal",
            "../",
            "pii",
        ],
    ) {
        return FailureClass::TaintSecurity;
    }

    // 2. Permission / Policy / Approval fail-closed
    if contains_any(
        &combined,
        &[
            "permission denied",
            "eacces",
            "eperm",
            "erofs",
            "read-only file system",
            "access denied",
            "unauthorized",
            "forbidden",
            "http 401",
            "http 403",
            "status 401",
            "status 403",
            "approval_",
            "approval required",
            "policy_deny",
            "pdp_deny",
            "denied by policy",
            "not allowed",
            "l2_supervised",
            "l3_forbidden",
            "auth token",
            "operation not permitted",
            "not permitted",
            "token expired",
            "invalid credentials",
            "unauthenticated",
            "claude_auto_mode_unchecked",
            "auto_mode_unchecked",
            "auto mode could not check",
            "auto mode can't check",
        ],
    ) {
        return FailureClass::PermissionPolicy;
    }

    // 3. Loop / Degeneration / Circuit breaker
    if contains_any(
        &combined,
        &[
            "loop_breaker",
            "loop detected",
            "circuit breaker",
            "repeated failure",
            "infinite loop",
            "max retries exceeded",
            "retry storm",
            "thrashing",
            "oscillat",
            "stalled loop",
        ],
    ) {
        return FailureClass::LoopDegeneration;
    }

    // 4. Resource conflict / Idempotency / Locking
    if contains_any(
        &combined,
        &[
            "idempotency",
            "duplicate",
            "already exists",
            "conflict",
            "http 409",
            "status 409",
            "fencing",
            "task_claim",
            "database is locked",
            "sqlite_busy",
            "ebusy",
            "resource busy",
            "lock held",
            "acquire lock",
            "address already in use",
            "port already in use",
            "eaddrinuse",
            "optimistic lock",
            "stale version",
            "file exists",
            "lock file",
            "lockfile",
            "deadlock",
            "serialization failure",
            "merge conflict",
            "cannot acquire",
            "already locked",
            "in use by another",
            "etxtbsy",
            "file locked",
            "duplicate key",
            "unique constraint",
        ],
    ) {
        return FailureClass::ResourceConflict;
    }

    // 4.5 Python inline/indentation errors (avoid "unexpected indent" matching "expected " in step 5)
    if contains_any(&combined, &["python_inline_script_error", "indentationerror"]) {
        return FailureClass::VerificationFail;
    }

    // 5. Schema / Argument mismatch
    if contains_any(
        &combined,
        &[
            "invalid argument",
            "invalid param",
            "invalid input",
            "invalid json",
            "missing required",
            "missing field",
            "unknown field",
            "unknown option",
            "unknown argument",
            "unexpected argument",
            "unrecognized subcommand",
            "schema",
            "deserialize",
            "serde",
            "type mismatch",
            "invalid type",
            "bad request",
            "http 400",
            "status 400",
            "parse error",
            "validation failed",
            "expected ",
            "target content not found",
            "no edits were applied",
            "multiple occurrences",
            "overlapping",
            "old_string not found",
            "json parse",
            "unexpected token",
            "eof while parsing",
            "missing arg",
            "missing argument",
            "invalid flag",
            "unknown flag",
            "bad argument",
            "malformed",
            "invalid utf-8",
            "invalid utf8",
            "invalid path",
            "must be absolute",
            "wrong number of arguments",
            "too many arguments",
            "too few arguments",
            "requires a value",
            "invalid value",
        ],
    ) {
        return FailureClass::SchemaArgMismatch;
    }

    // 6. Environment contract (missing binaries/files/imports/toolchain)
    if contains_any(
        &combined,
        &[
            "command not found",
            "no such file or directory",
            "no such command",
            "not found in path",
            "failed to spawn",
            "os error 2",
            "enoent",
            "module not found",
            "modulenotfounderror",
            "importerror",
            "unresolved import",
            "cannot find module",
            "cannot find binary",
            "executable not found",
            "missing binary",
            "env var",
            "environment variable",
            "not installed",
            "toolchain",
            "rustup",
            "unsupported platform",
            "version mismatch",
            "path not found",
            "file not found",
            "no space left",
            "disk full",
            "enospc",
            "out of memory",
            "oom killer",
            "cannot open shared",
            "shared library",
            "cargo.toml",
            "package.json",
            "virtual environment",
            "not set",
            "missing env",
            "agent_body_not_initialized",
            "not_initialized",
            "尚未初始化",
        ],
    ) {
        return FailureClass::EnvContract;
    }

    // 6.5 Cancellation / Output truncation (avoid misclassifying as verification failure when paired with exit code)
    if contains_any(
        &combined,
        &[
            "output_truncated",
            "output was truncated",
            "context canceled",
            "context deadline exceeded",
            "playwright_timeout_or_locator_error",
            "playwright._impl._errors.timeouterror",
        ],
    ) {
        return FailureClass::TransientIoNet;
    }

    // 7. Verification / Test / Build / Integrity failures
    if contains_any(
        &combined,
        &[
            "assertion failed",
            "assert_eq",
            "assert_ne",
            "test failed",
            "tests failed",
            "verification failed",
            "verify_gate",
            "tampered",
            "sha256 mismatch",
            "sha-256 mismatch",
            "hash mismatch",
            "checksum mismatch",
            "integrity check failed",
            "compile error",
            "could not compile",
            "error[e",
            "cannot borrow",
            "syntax error",
            "syntaxerror",
            "indentationerror",
            "python_inline_script_error",
            "python_script_runtime_error",
            "make_target_failed",
            "traceback (most recent call last)",
            "typeerror",
            "referenceerror",
            "build failed",
            "clippy",
            "lint failed",
            "make: ***",
            "test result: failed",
            "panicked at",
            "failures:",
            "code_hygiene",
            "quality-gate",
            "cargo test",
            "cargo check",
            "cargo build",
            "rustc",
            "pytest",
            "assertionerror",
            "unittest",
            "jest",
            "vitest",
            "tsc",
            "error ts",
            "npm err!",
            "npm error",
            "eslint",
            "flake8",
            "mypy",
            "go test",
            "traceback",
            "exit code",
            "exited with code",
            "exit status",
            "non-zero exit",
            "failed with status",
            "command failed",
            "nonzero",
        ],
    ) {
        return FailureClass::VerificationFail;
    }

    // 8. Transient I/O / Network / Rate limits
    if contains_any(
        &combined,
        &[
            "timeout",
            "timed out",
            "etimedout",
            "connection reset",
            "connection refused",
            "econnreset",
            "econnrefused",
            "broken pipe",
            "epipe",
            "network unreachable",
            "dns",
            "temporary failure",
            "temporarily unavailable",
            "http 429",
            "status 429",
            "rate limit",
            "http 502",
            "http 503",
            "http 504",
            "status 502",
            "status 503",
            "status 504",
            "eagain",
            "unexpected eof",
            "tls handshake",
            "ssl error",
            "io error",
            "upstream_rpc_error",
            "deadline exceeded",
            "socket hang up",
            "network error",
            "fetch failed",
            "could not resolve",
            "name or service not known",
            "service unavailable",
            "gateway timeout",
            "bad gateway",
            "ssl handshake",
            "connection closed",
            "stream reset",
            "ehostunreach",
            "enetunreach",
            "eai_again",
            "too many requests",
        ],
    ) {
        return FailureClass::TransientIoNet;
    }

    FailureClass::Other
}

fn build_telemetry_event(
    brain_client: &str,
    tool_name: &str,
    class: FailureClass,
    error_code: Option<&str>,
) -> HookTelemetryEvent {
    let safe_tool = tool_name
        .trim()
        .chars()
        .take(80)
        .collect::<String>();
    let detail = match sanitize_error_code(error_code) {
        Some(code) => format!("class={} code={code}", class.as_str()),
        None => format!("class={}", class.as_str()),
    };
    HookTelemetryEvent {
        kind: TELEMETRY_KIND_FAILURE_TAXONOMY.to_string(),
        brain_client: if brain_client.trim().is_empty() {
            "unknown".to_string()
        } else {
            brain_client.trim().to_string()
        },
        tool_name: safe_tool,
        action_kind: class.as_str().to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: "classified".to_string(),
        detail,
    }
}

/// 分类并尽力而为上报零 Token 遥测（不含任何原始报错正文/凭据）
pub fn record_classified_failure(
    brain_client: &str,
    tool_name: &str,
    error_code: Option<&str>,
    error_msg: &str,
) -> FailureClass {
    let class = classify_failure(tool_name, error_code, error_msg);
    let ev = build_telemetry_event(brain_client, tool_name, class, error_code);
    record_hook_telemetry_best_effort(&ev);
    class
}

/// 在已持有 `Storage` 的慢路径中分类并上报零 Token 遥测（不含任何原始报错正文/凭据）
pub fn record_classified_failure_with_storage(
    storage: &Storage,
    brain_client: &str,
    tool_name: &str,
    error_code: Option<&str>,
    error_msg: &str,
) -> FailureClass {
    let class = classify_failure(tool_name, error_code, error_msg);
    let ev = build_telemetry_event(brain_client, tool_name, class, error_code);
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
    class
}

/// 从 `hook_telemetry` 流事件汇总故障类别计数 (`class_snake_case -> count`)
pub fn summarize_failure_taxonomy(events: &[KernelEventRecord]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for ev in events {
        let is_ft = ev.event_type == "hook.telemetry.failure_taxonomy"
            || ev.payload.get("kind").and_then(Value::as_str)
                == Some(TELEMETRY_KIND_FAILURE_TAXONOMY);
        if !is_ft {
            continue;
        }
        let raw_cls = ev
            .payload
            .get("action_kind")
            .and_then(Value::as_str)
            .unwrap_or("other");
        let cls = FailureClass::parse_str(raw_cls)
            .unwrap_or(FailureClass::Other)
            .as_str()
            .to_string();
        *counts.entry(cls).or_insert(0) += 1;
    }
    counts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::load_recent_hook_telemetry_events;

    #[test]
    fn classifies_all_nine_variants_deterministically() {
        assert_eq!(
            classify_failure("run_command", None, "bash: jq: command not found"),
            FailureClass::EnvContract
        );
        assert_eq!(
            classify_failure("edit_file", Some("APPROVAL_PAYLOAD_MISMATCH"), "denied by policy"),
            FailureClass::PermissionPolicy
        );
        assert_eq!(
            classify_failure("mcp_tool", None, "invalid argument: missing required field `id`"),
            FailureClass::SchemaArgMismatch
        );
        assert_eq!(
            classify_failure("file_delete", Some("IDEMPOTENCY_DUPLICATE_BLOCKED"), "duplicate call"),
            FailureClass::ResourceConflict
        );
        assert_eq!(
            classify_failure("http_fetch", None, "connection reset by peer (timed out)"),
            FailureClass::TransientIoNet
        );
        assert_eq!(
            classify_failure("run_command", None, "loop_breaker triggered: repeated failure"),
            FailureClass::LoopDegeneration
        );
        assert_eq!(
            classify_failure("write_file", None, "taint escalation blocked potential exfiltration"),
            FailureClass::TaintSecurity
        );
        assert_eq!(
            classify_failure("cargo_test", None, "assertion failed: left == right (test failed)"),
            FailureClass::VerificationFail
        );
        assert_eq!(classify_failure("", None, ""), FailureClass::Other);
        assert_eq!(
            classify_failure("custom_tool", None, "opaque mysterious glitch"),
            FailureClass::Other
        );
        // Determinism check
        let a = classify_failure("run_command", Some("ENOENT"), "No such file or directory");
        let b = classify_failure("run_command", Some("ENOENT"), "No such file or directory");
        assert_eq!(a, b);
    }

    #[test]
    fn records_zero_secret_telemetry_and_summarizes_counts() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let secret = "sk-SUPER-SECRET-NEVER-PERSIST-987654";
        let c1 = record_classified_failure_with_storage(
            &storage,
            "mcp_gateway",
            "db_write",
            Some("EACCES"),
            &format!("permission denied token={secret}"),
        );
        let c2 = record_classified_failure_with_storage(
            &storage,
            "mcp_gateway",
            "http_call",
            Some("ETIMEDOUT"),
            &format!("timed out bearer {secret}"),
        );
        let c3 = record_classified_failure_with_storage(
            &storage,
            "mcp_gateway",
            "db_write",
            None,
            "unauthorized access",
        );
        assert_eq!(c1, FailureClass::PermissionPolicy);
        assert_eq!(c2, FailureClass::TransientIoNet);
        assert_eq!(c3, FailureClass::PermissionPolicy);

        let stored = load_recent_hook_telemetry_events(
            &storage,
            Some(TELEMETRY_KIND_FAILURE_TAXONOMY),
            None,
            20,
        );
        assert_eq!(stored.len(), 3);
        let serialized = serde_json::to_string(&stored).expect("serialize");
        assert!(!serialized.contains(secret));
        assert!(!serialized.contains("bearer"));
        assert!(stored.iter().all(|s| s.event.outcome == "classified"));

        let kernel_evs = storage
            .provider()
            .event_query(&agent_body_sdk::EventQueryFilter {
                stream: Some(crate::hooks::telemetry_sink::HOOK_TELEMETRY_STREAM.to_string()),
                ..Default::default()
            })
            .expect("query");
        let summary = summarize_failure_taxonomy(&kernel_evs);
        assert_eq!(summary.get("permission_policy").copied(), Some(2));
        assert_eq!(summary.get("transient_io_net").copied(), Some(1));
    }

    #[test]
    fn wave5_verification_edit_and_env_patterns() {
        for msg in [
            "make: *** [Makefile:12: test] Error 2",
            "test result: FAILED. 1 passed; 1 failed",
            "thread 'main' panicked at src/main.rs:10:5",
            "failures:\n    foo_test",
            "code_hygiene failed: unwrap found",
            "quality-gate failed",
        ] {
            assert_eq!(classify_failure("run_command", None, msg), FailureClass::VerificationFail, "msg={msg}");
        }
        for msg in [
            "target content not found in file",
            "no edits were applied",
            "multiple occurrences matched target",
            "overlapping edits detected",
            "old_string not found",
        ] {
            assert_eq!(classify_failure("edit_file", None, msg), FailureClass::SchemaArgMismatch, "msg={msg}");
        }
        for msg in [
            "binary not found in PATH",
            "failed to spawn process",
            "No such command: foo",
        ] {
            assert_eq!(classify_failure("run_command", None, msg), FailureClass::EnvContract, "msg={msg}");
        }
    }

    #[test]
    fn wave6_dev_ops_non_other_rate_over_90_pct() {
        let samples = [
            ("run_command", "cargo test --lib exited with code 101"),
            ("run_command", "rustc failed to compile crate"),
            ("run_command", "pytest tests/test_api.py AssertionError"),
            ("run_command", "tsc --noEmit error TS2322"),
            ("run_command", "npm ERR! missing script build"),
            ("run_command", "command failed with exit status 1"),
            ("run_command", "request deadline exceeded"),
            ("run_command", "connection refused on 127.0.0.1:5432"),
            ("run_command", "could not resolve host: api.example.com"),
            ("run_command", "too many requests (HTTP 429)"),
            ("run_command", "operation not permitted"),
            ("run_command", "no space left on device"),
            ("run_command", "environment variable API_KEY not set"),
            ("run_command", "lockfile already locked by another process"),
            ("run_command", "merge conflict in src/lib.rs"),
            ("run_command", "duplicate key value violates unique constraint"),
            ("edit_file", "json parse error: unexpected token"),
            ("edit_file", "missing argument --config"),
            ("edit_file", "path must be absolute"),
            ("run_command", "totally opaque custom sentinel xyz123"),
        ];
        let classified = samples
            .iter()
            .filter(|(tool, msg)| classify_failure(tool, None, msg) != FailureClass::Other)
            .count();
        let pct = classified as f64 / samples.len() as f64;
        assert!(pct >= 0.90, "expected >= 90% non-other, got {:.1}% ({classified}/{})", pct * 100.0, samples.len());
    }

    #[test]
    fn wave11_classifies_legacy_other_codes_and_combined_truncation() {
        assert_eq!(
            classify_failure("run_command", Some("AGENT_BODY_NOT_INITIALIZED"), "仓库尚未初始化"),
            FailureClass::EnvContract
        );
        assert_eq!(
            classify_failure("run_command", Some("OUTPUT_TRUNCATED"), "Command exited with code 1. output was truncated"),
            FailureClass::TransientIoNet
        );
        assert_eq!(
            classify_failure("run_command", None, "Command exited with code 2. context canceled"),
            FailureClass::TransientIoNet
        );
        assert_eq!(
            classify_failure("run_command", Some("PYTHON_INLINE_SCRIPT_ERROR"), "IndentationError: unexpected indent"),
            FailureClass::VerificationFail
        );
        assert_eq!(
            classify_failure("run_command", Some("PYTHON_SCRIPT_RUNTIME_ERROR"), "RuntimeError: boom"),
            FailureClass::VerificationFail
        );
        assert_eq!(
            classify_failure("run_command", Some("MAKE_TARGET_FAILED"), "make: *** [Makefile:90: verify-tooling] Error 1"),
            FailureClass::VerificationFail
        );
        assert_eq!(
            classify_failure("run_command", None, "Traceback (most recent call last):\n  File \"a.py\", line 1\nRuntimeError: x"),
            FailureClass::VerificationFail
        );
    }

    #[test]
    fn wave18_classifies_playwright_timeout_and_claude_auto_mode_unchecked() {
        assert_eq!(
            classify_failure(
                "run_command",
                Some("CLAUDE_AUTO_MODE_UNCHECKED"),
                "Error: Auto mode could not check some actions Claude tried [auto_mode_unchecked]",
            ),
            FailureClass::PermissionPolicy
        );
        assert_eq!(
            classify_failure(
                "run_command",
                Some("PLAYWRIGHT_TIMEOUT_OR_LOCATOR_ERROR"),
                "Command exited with code 1.\nTraceback (most recent call last):\nplaywright._impl._errors.TimeoutError: Page.goto: Timeout 20000ms exceeded.",
            ),
            FailureClass::TransientIoNet
        );
        assert_eq!(
            classify_failure(
                "run_command",
                None,
                "Command exited with code 1.\nTraceback (most recent call last):\nplaywright._impl._errors.TimeoutError: Locator.click: Timeout 30000ms exceeded.",
            ),
            FailureClass::TransientIoNet
        );
    }
}
