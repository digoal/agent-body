//! 写操作/副作用工具幂等去重守卫 (`idempotency_guard`) — Wave 4
//!
//! - 零新增 SQLite 表、零新增 Storage SPI 方法、零额外 LLM Token；
//! - 复用既有 `kernel_event_log` 流 (`stream = "idempotency_guard"`) 与 `hook_telemetry` 流；
//! - 仅持久化 SHA-256 指纹与元信息，绝不落盘原始参数载荷或凭据明文；
//! - 仅在副作用调用**成功** (`succeeded = true`) 时提交去重锁；失败调用保持可安全重试。

use agent_body_sdk::{
    canonical_json_string, sha256_hex as sdk_sha256_hex, EventQueryFilter, KernelEventRecord,
    KERNEL_EVENT_SCHEMA_VERSION,
};
use anyhow::{Context, Result};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const IDEMPOTENCY_STREAM: &str = "idempotency_guard";
pub const DEFAULT_IDEMPOTENCY_TTL_SECS: i64 = 600;
const MIN_IDEMPOTENCY_TTL_SECS: i64 = 1;
const MAX_IDEMPOTENCY_TTL_SECS: i64 = 86_400;
const MAX_EXPLICIT_KEY_LEN: usize = 256;
const MAX_DETAIL_BYTES: usize = 240;

pub const IDEMPOTENCY_BLOCK_CODE: &str = "IDEMPOTENCY_DUPLICATE_BLOCKED";
pub const IDEMPOTENCY_EVENT_IN_FLIGHT: &str = "idempotency.in_flight";
pub const IDEMPOTENCY_EVENT_COMMITTED: &str = "idempotency.committed";
pub const IDEMPOTENCY_EVENT_BLOCKED: &str = "idempotency.blocked";
pub const TELEMETRY_KIND_IDEMPOTENCY: &str = "idempotency_guard";

/// Wave 5 (RFC 30 REQ-5): 幂等状态机（区分在途并发锁与已完成回放）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdempotencyStatus {
    InFlight,
    #[default]
    Completed,
    FailedRetryable,
}

const READONLY_EXACT_NAMES: &[&str] = &[
    "ping",
    "echo",
    "health",
    "healthz",
    "ready",
    "readyz",
    "status",
    "version",
    "whoami",
    "brief",
    "info",
    "metrics",
    "help",
    "schema",
    "capabilities",
    "list",
    "read",
    "get",
    "search",
    "query",
    "find",
    "inspect",
    "check",
    "stat",
    "describe",
    "verify",
    "audit",
    "count",
    "preview",
    "explain",
    "lookup",
    "resolve",
    "show",
    "view",
    "cat",
    "head",
    "tail",
    "diff",
    "select",
    "noop",
    "time",
    "now",
    "uuid",
    "calc",
    "format",
    "parse",
    "validate",
    "lint",
    "estimate",
    "quote",
    "summarize",
];

const READONLY_PREFIXES: &[&str] = &[
    "get_",
    "list_",
    "read_",
    "search_",
    "query_",
    "describe_",
    "inspect_",
    "check_",
    "fetch_",
    "stat_",
    "find_",
    "verify_",
    "audit_",
    "brief_",
    "count_",
    "preview_",
    "explain_",
    "lookup_",
    "resolve_",
    "show_",
    "view_",
    "cat_",
    "head_",
    "tail_",
    "diff_",
    "load_",
    "poll_",
    "watch_",
    "select_",
    "validate_",
    "parse_",
    "format_",
    "summarize_",
    "calculate_",
    "is_",
    "has_",
    "can_",
];

/// 幂等校验与记录输入参数
#[derive(Debug, Clone)]
pub struct IdempotencyCheckInput<'a> {
    pub server: &'a str,
    pub tool: &'a str,
    pub args: &'a Value,
    pub caller_scope: &'a str,
    pub header_key: Option<&'a str>,
    pub ttl_secs: i64,
    pub brain_client: &'a str,
}

impl<'a> IdempotencyCheckInput<'a> {
    pub fn new(
        server: &'a str,
        tool: &'a str,
        args: &'a Value,
        caller_scope: &'a str,
    ) -> Self {
        Self {
            server,
            tool,
            args,
            caller_scope,
            header_key: None,
            ttl_secs: DEFAULT_IDEMPOTENCY_TTL_SECS,
            brain_client: "mcp_gateway",
        }
    }

    pub fn with_header_key(mut self, header_key: Option<&'a str>) -> Self {
        self.header_key = header_key;
        self
    }

    pub fn with_ttl_secs(mut self, ttl_secs: i64) -> Self {
        self.ttl_secs = ttl_secs;
        self
    }

    pub fn with_brain_client(mut self, brain_client: &'a str) -> Self {
        self.brain_client = brain_client;
        self
    }
}

/// 持久化在 `kernel_event_log(stream="idempotency_guard")` 的无敏感载荷记录
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdempotencyRecord {
    pub fingerprint: String,
    pub key_source: String,
    pub server: String,
    pub tool: String,
    pub caller_scope: String,
    pub outcome: String,
    pub succeeded: bool,
    pub ttl_secs: i64,
    pub recorded_at_epoch: i64,
    pub expires_at_epoch: i64,
    pub recorded_at: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_event_id: Option<String>,
    #[serde(default)]
    pub status: IdempotencyStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_summary: Option<String>,
}

/// 对外只读查询返回的幂等记录视图
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredIdempotencyRecord {
    pub event_id: String,
    pub occurred_at: String,
    pub record: IdempotencyRecord,
}

/// 幂等守卫裁决结果
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum IdempotencyDecision {
    Allow {
        fingerprint: String,
        key_source: String,
        mutating: bool,
    },
    Exempt {
        reason: String,
    },
    Block {
        code: String,
        fingerprint: String,
        key_source: String,
        matched_event_id: String,
        matched_at: String,
        expires_at: String,
        retry_after_secs: i64,
        reason: String,
    },
}

fn normalize_ttl(ttl_secs: i64) -> i64 {
    if ttl_secs <= 0 {
        DEFAULT_IDEMPOTENCY_TTL_SECS
    } else {
        ttl_secs.clamp(MIN_IDEMPOTENCY_TTL_SECS, MAX_IDEMPOTENCY_TTL_SECS)
    }
}

fn epoch_to_rfc3339(epoch: i64) -> String {
    let dt: DateTime<Utc> = Utc
        .timestamp_opt(epoch, 0)
        .single()
        .unwrap_or_else(Utc::now);
    dt.to_rfc3339()
}

fn qualified_tool_name(server: &str, tool: &str) -> String {
    let s = server.trim();
    let t = tool.trim();
    if s.is_empty() {
        t.to_string()
    } else {
        format!("{s}__{t}")
    }
}

fn fp_prefix(fp: &str) -> &str {
    &fp[..12.min(fp.len())]
}

/// 提取可选显式幂等键（优先 header，其次参数中的 `idempotency_key` / `idempotencyKey`）
pub fn extract_explicit_idempotency_key(args: &Value, header_key: Option<&str>) -> Option<String> {
    let candidate = header_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            args.get("idempotency_key")
                .or_else(|| args.get("idempotencyKey"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })?;
    if candidate.len() > MAX_EXPLICIT_KEY_LEN {
        let mut end = MAX_EXPLICIT_KEY_LEN;
        while end > 0 && !candidate.is_char_boundary(end) {
            end -= 1;
        }
        return Some(candidate[..end].to_string());
    }
    Some(candidate.to_string())
}

/// 计算规范 SHA-256 幂等指纹（键序无关；返回 `(hex_digest, key_source)`）
pub fn compute_fingerprint(
    server: &str,
    tool: &str,
    args: &Value,
    caller_scope: &str,
    explicit_key: Option<&str>,
) -> (String, &'static str) {
    let norm_server = server.trim().to_ascii_lowercase();
    let norm_tool = tool.trim().to_ascii_lowercase();
    let norm_scope = caller_scope.trim();
    if let Some(key) = explicit_key.map(str::trim).filter(|s| !s.is_empty()) {
        let canonical = canonical_json_string(&json!({
            "caller_scope": norm_scope,
            "explicit_key": key,
            "mode": "explicit_key",
            "server": norm_server,
            "tool": norm_tool,
        }));
        (sdk_sha256_hex(canonical.as_bytes()), "explicit_key")
    } else {
        let canonical = canonical_json_string(&json!({
            "args": args,
            "caller_scope": norm_scope,
            "mode": "canonical_args",
            "server": norm_server,
            "tool": norm_tool,
        }));
        (sdk_sha256_hex(canonical.as_bytes()), "canonical_args")
    }
}

/// 判断工具调用是否具备潜在写副作用（只读前缀/探针名称与 `dry_run=true` 豁免）
pub fn is_mutating_tool(tool_name: &str, args: &Value) -> bool {
    let is_dry_run = args
        .get("dry_run")
        .or_else(|| args.get("dryRun"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if is_dry_run {
        return false;
    }
    let bare = tool_name
        .trim()
        .rsplit("__")
        .next()
        .unwrap_or(tool_name.trim());
    let norm = bare.to_ascii_lowercase().replace('-', "_");
    if norm.is_empty() {
        return false;
    }
    if READONLY_EXACT_NAMES.contains(&norm.as_str()) {
        return false;
    }
    if READONLY_PREFIXES.iter().any(|p| norm.starts_with(p)) {
        return false;
    }
    true
}

fn emit_telemetry(
    storage: &Storage,
    brain_client: &str,
    tool_name: &str,
    action_kind: &str,
    outcome: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_IDEMPOTENCY.to_string(),
        brain_client: if brain_client.trim().is_empty() {
            "mcp_gateway".to_string()
        } else {
            brain_client.trim().to_string()
        },
        tool_name: tool_name.to_string(),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: truncate_utf8_bytes(detail.trim(), MAX_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

fn append_record(
    storage: &Storage,
    event_type: &str,
    record: &IdempotencyRecord,
) -> Result<String> {
    let event_id = format!("idem-{}-{}", &record.fingerprint[..12.min(record.fingerprint.len())], uuid::Uuid::new_v4().simple());
    let payload = serde_json::to_value(record).context("序列化幂等守卫记录失败")?;
    let payload_str = serde_json::to_string(&payload).context("编码幂等守卫记录失败")?;
    let entity = qualified_tool_name(&record.server, &record.tool);
    let event = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: event_id.clone(),
        stream: IDEMPOTENCY_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: (!entity.is_empty()).then_some(entity),
        occurred_at: record.recorded_at.clone(),
        payload,
        evidence_sha256: sdk_sha256_hex(payload_str.as_bytes()),
        action: None,
    };
    storage
        .provider()
        .event_append(IDEMPOTENCY_STREAM, &event)
        .context("写入幂等守卫事件流失败")?;
    Ok(event_id)
}

/// 在当前系统时钟下校验调用是否重复
pub fn check_or_block(storage: &Storage, input: &IdempotencyCheckInput<'_>) -> IdempotencyDecision {
    check_or_block_at(storage, input, Utc::now().timestamp())
}

/// 在注入时间戳 `now_epoch` 下执行确定性幂等校验（便于无 `sleep` 单元测试）
pub fn check_or_block_at(
    storage: &Storage,
    input: &IdempotencyCheckInput<'_>,
    now_epoch: i64,
) -> IdempotencyDecision {
    if !is_mutating_tool(input.tool, input.args) {
        let is_dry_run = input
            .args
            .get("dry_run")
            .or_else(|| input.args.get("dryRun"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        return IdempotencyDecision::Exempt {
            reason: if is_dry_run {
                "dry_run_exempt".to_string()
            } else {
                "readonly_tool_exempt".to_string()
            },
        };
    }

    let ttl = normalize_ttl(input.ttl_secs);
    let explicit_key = extract_explicit_idempotency_key(input.args, input.header_key);
    let (fingerprint, key_source) = compute_fingerprint(
        input.server,
        input.tool,
        input.args,
        input.caller_scope,
        explicit_key.as_deref(),
    );
    let qname = qualified_tool_name(input.server, input.tool);
    let since_iso = epoch_to_rfc3339(now_epoch.saturating_sub(MAX_IDEMPOTENCY_TTL_SECS));

    let filter = EventQueryFilter {
        stream: Some(IDEMPOTENCY_STREAM.to_string()),
        event_type: Some(IDEMPOTENCY_EVENT_COMMITTED.to_string()),
        since_iso: Some(since_iso),
        limit: 0,
        ..Default::default()
    };
    let records = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[IdempotencyGuard][WARN] 查询幂等记录失败，fail-open 放行 ({}): {}", qname, err);
            return IdempotencyDecision::Allow {
                fingerprint,
                key_source: key_source.to_string(),
                mutating: true,
            };
        }
    };

    let matched = records.into_iter().rev().find_map(|ev| {
        let rec: IdempotencyRecord = serde_json::from_value(ev.payload).ok()?;
        if rec.succeeded && rec.fingerprint == fingerprint && now_epoch < rec.expires_at_epoch {
            Some((ev.event_id, rec))
        } else {
            None
        }
    });

    if let Some((matched_event_id, matched_rec)) = matched {
        let retry_after_secs = matched_rec.expires_at_epoch.saturating_sub(now_epoch).max(1);
        let now_rfc = epoch_to_rfc3339(now_epoch);
        let block_rec = IdempotencyRecord {
            fingerprint: fingerprint.clone(),
            key_source: key_source.to_string(),
            server: input.server.trim().to_string(),
            tool: input.tool.trim().to_string(),
            caller_scope: input.caller_scope.trim().to_string(),
            outcome: "blocked".to_string(),
            succeeded: false,
            ttl_secs: ttl,
            recorded_at_epoch: now_epoch,
            expires_at_epoch: matched_rec.expires_at_epoch,
            recorded_at: now_rfc,
            expires_at: matched_rec.expires_at.clone(),
            prev_event_id: Some(matched_event_id.clone()),
            status: matched_rec.status,
            response_summary: matched_rec.response_summary.clone(),
        };
        if let Err(err) = append_record(storage, IDEMPOTENCY_EVENT_BLOCKED, &block_rec) {
            eprintln!("[IdempotencyGuard][WARN] 记录重复拦截事件失败: {}", err);
        }
        emit_telemetry(
            storage,
            input.brain_client,
            &qname,
            "duplicate_block",
            "blocked",
            &format!("fp={} src={} matched={matched_event_id}", fp_prefix(&fingerprint), key_source),
        );
        return IdempotencyDecision::Block {
            code: IDEMPOTENCY_BLOCK_CODE.to_string(),
            reason: format!(
                "Duplicate mutating tool call `{qname}` blocked within {ttl}s idempotency window (fp={}, retry_after={retry_after_secs}s).",
                fp_prefix(&fingerprint)
            ),
            fingerprint,
            key_source: key_source.to_string(),
            matched_event_id,
            matched_at: matched_rec.recorded_at,
            expires_at: matched_rec.expires_at,
            retry_after_secs,
        };
    }

    IdempotencyDecision::Allow {
        fingerprint,
        key_source: key_source.to_string(),
        mutating: true,
    }
}

/// 在当前系统时钟下记录写操作执行结果（仅 `succeeded=true` 提交去重锁）
pub fn record_execution_outcome(
    storage: &Storage,
    input: &IdempotencyCheckInput<'_>,
    succeeded: bool,
) -> Result<Option<IdempotencyRecord>> {
    record_execution_outcome_at(storage, input, succeeded, Utc::now().timestamp())
}

/// 在注入时间戳 `now_epoch` 下记录写操作执行结果（失败调用不落锁，保持可安全重试）
pub fn record_execution_outcome_at(
    storage: &Storage,
    input: &IdempotencyCheckInput<'_>,
    succeeded: bool,
    now_epoch: i64,
) -> Result<Option<IdempotencyRecord>> {
    if !is_mutating_tool(input.tool, input.args) {
        return Ok(None);
    }
    let ttl = normalize_ttl(input.ttl_secs);
    let explicit_key = extract_explicit_idempotency_key(input.args, input.header_key);
    let (fingerprint, key_source) = compute_fingerprint(
        input.server,
        input.tool,
        input.args,
        input.caller_scope,
        explicit_key.as_deref(),
    );
    let qname = qualified_tool_name(input.server, input.tool);

    if !succeeded {
        emit_telemetry(
            storage,
            input.brain_client,
            &qname,
            "release_retryable",
            "failed_retryable",
            &format!("fp={} src={} retryable=true", fp_prefix(&fingerprint), key_source),
        );
        return Ok(None);
    }

    let expires_at_epoch = now_epoch.saturating_add(ttl);
    let record = IdempotencyRecord {
        fingerprint: fingerprint.clone(),
        key_source: key_source.to_string(),
        server: input.server.trim().to_string(),
        tool: input.tool.trim().to_string(),
        caller_scope: input.caller_scope.trim().to_string(),
        outcome: "committed".to_string(),
        succeeded: true,
        ttl_secs: ttl,
        recorded_at_epoch: now_epoch,
        expires_at_epoch,
        recorded_at: epoch_to_rfc3339(now_epoch),
        expires_at: epoch_to_rfc3339(expires_at_epoch),
        prev_event_id: None,
        status: IdempotencyStatus::Completed,
        response_summary: None,
    };
    append_record(storage, IDEMPOTENCY_EVENT_COMMITTED, &record)?;
    emit_telemetry(
        storage,
        input.brain_client,
        &qname,
        "commit_lock",
        "committed",
        &format!("fp={} src={} ttl={ttl}", fp_prefix(&fingerprint), key_source),
    );
    Ok(Some(record))
}

/// Wave 5 (RFC 30 REQ-5): 获取 `IN_PROGRESS` 在途锁；若已完成则携带 `response_summary` 供重试回放。
pub fn acquire_in_flight_lock(
    storage: &Storage,
    input: &IdempotencyCheckInput<'_>,
) -> IdempotencyDecision {
    acquire_in_flight_lock_at(storage, input, Utc::now().timestamp())
}

pub fn acquire_in_flight_lock_at(
    storage: &Storage,
    input: &IdempotencyCheckInput<'_>,
    now_epoch: i64,
) -> IdempotencyDecision {
    if !is_mutating_tool(input.tool, input.args) {
        return IdempotencyDecision::Exempt {
            reason: "readonly_tool".to_string(),
        };
    }
    let decision = check_or_block_at(storage, input, now_epoch);
    if matches!(decision, IdempotencyDecision::Block { .. }) {
        return decision;
    }
    let ttl = normalize_ttl(input.ttl_secs).min(120);
    let explicit_key = extract_explicit_idempotency_key(input.args, input.header_key);
    let (fingerprint, key_source) = compute_fingerprint(
        input.server,
        input.tool,
        input.args,
        input.caller_scope,
        explicit_key.as_deref(),
    );
    // 检查是否存在未过期的 InFlight 锁
    let since_iso = epoch_to_rfc3339(now_epoch.saturating_sub(MAX_IDEMPOTENCY_TTL_SECS));
    let filter = EventQueryFilter {
        stream: Some(IDEMPOTENCY_STREAM.to_string()),
        event_type: Some(IDEMPOTENCY_EVENT_IN_FLIGHT.to_string()),
        since_iso: Some(since_iso),
        limit: 0,
        ..Default::default()
    };
    let events = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[IdempotencyGuard][WARN] 查询在途锁失败，fail-open 放行: {}", err);
            Vec::new()
        }
    };
    let active_flight = events.into_iter().find_map(|ev| {
        let rec = serde_json::from_value::<IdempotencyRecord>(ev.payload).ok()?;
        if rec.status == IdempotencyStatus::InFlight
            && rec.fingerprint == fingerprint
            && now_epoch < rec.expires_at_epoch
        {
            Some((ev.event_id, rec))
        } else {
            None
        }
    });
    if let Some((matched_event_id, matched_rec)) = active_flight {
        let retry_after_secs = matched_rec.expires_at_epoch.saturating_sub(now_epoch).max(1);
        let qname = qualified_tool_name(input.server, input.tool);
        emit_telemetry(
            storage,
            input.brain_client,
            &qname,
            "duplicate_block",
            "blocked",
            &format!("fp={} in_flight={matched_event_id}", fp_prefix(&fingerprint)),
        );
        return IdempotencyDecision::Block {
            code: "IDEMPOTENCY_IN_FLIGHT".to_string(),
            fingerprint,
            key_source: key_source.to_string(),
            matched_event_id,
            matched_at: matched_rec.recorded_at,
            expires_at: matched_rec.expires_at,
            retry_after_secs,
            reason: format!("Mutating call `{qname}` is currently in progress; retry after {retry_after_secs}s."),
        };
    }

    let expires_at_epoch = now_epoch.saturating_add(ttl);
    let lock_rec = IdempotencyRecord {
        fingerprint: fingerprint.clone(),
        key_source: key_source.to_string(),
        server: input.server.trim().to_string(),
        tool: input.tool.trim().to_string(),
        caller_scope: input.caller_scope.trim().to_string(),
        outcome: "in_flight".to_string(),
        succeeded: false,
        ttl_secs: ttl,
        recorded_at_epoch: now_epoch,
        expires_at_epoch,
        recorded_at: epoch_to_rfc3339(now_epoch),
        expires_at: epoch_to_rfc3339(expires_at_epoch),
        prev_event_id: None,
        status: IdempotencyStatus::InFlight,
        response_summary: None,
    };
    if let Err(err) = append_record(storage, IDEMPOTENCY_EVENT_IN_FLIGHT, &lock_rec) {
        eprintln!("[IdempotencyGuard][WARN] 写入 IN_FLIGHT 锁失败: {}", err);
    }
    IdempotencyDecision::Allow {
        fingerprint,
        key_source: key_source.to_string(),
        mutating: true,
    }
}

/// Wave 5 (RFC 30 REQ-5): 提交结果并可选缓存脱敏响应摘要供重试安全回放。
pub fn record_execution_outcome_with_summary_at(
    storage: &Storage,
    input: &IdempotencyCheckInput<'_>,
    succeeded: bool,
    response_summary: Option<&str>,
    now_epoch: i64,
) -> Result<Option<IdempotencyRecord>> {
    if !is_mutating_tool(input.tool, input.args) {
        return Ok(None);
    }
    if !succeeded {
        return record_execution_outcome_at(storage, input, false, now_epoch);
    }
    let ttl = normalize_ttl(input.ttl_secs);
    let explicit_key = extract_explicit_idempotency_key(input.args, input.header_key);
    let (fingerprint, key_source) = compute_fingerprint(
        input.server,
        input.tool,
        input.args,
        input.caller_scope,
        explicit_key.as_deref(),
    );
    let qname = qualified_tool_name(input.server, input.tool);
    let expires_at_epoch = now_epoch.saturating_add(ttl);
    let record = IdempotencyRecord {
        fingerprint: fingerprint.clone(),
        key_source: key_source.to_string(),
        server: input.server.trim().to_string(),
        tool: input.tool.trim().to_string(),
        caller_scope: input.caller_scope.trim().to_string(),
        outcome: "committed".to_string(),
        succeeded: true,
        ttl_secs: ttl,
        recorded_at_epoch: now_epoch,
        expires_at_epoch,
        recorded_at: epoch_to_rfc3339(now_epoch),
        expires_at: epoch_to_rfc3339(expires_at_epoch),
        prev_event_id: None,
        status: IdempotencyStatus::Completed,
        response_summary: response_summary.map(|s| truncate_utf8_bytes(s.trim(), MAX_DETAIL_BYTES)),
    };
    append_record(storage, IDEMPOTENCY_EVENT_COMMITTED, &record)?;
    emit_telemetry(
        storage,
        input.brain_client,
        &qname,
        "commit_lock",
        "committed",
        &format!("fp={} src={} ttl={ttl}", fp_prefix(&fingerprint), key_source),
    );
    Ok(Some(record))
}

/// 只读查询最近的幂等守卫记录（最新在前，不含任何原始参数或凭据）
pub fn list_recent_records(storage: &Storage, limit: usize) -> Vec<StoredIdempotencyRecord> {
    let filter = EventQueryFilter {
        stream: Some(IDEMPOTENCY_STREAM.to_string()),
        limit: 0,
        ..Default::default()
    };
    let records = match storage.provider().event_query(&filter) {
        Ok(list) => list,
        Err(err) => {
            eprintln!("[IdempotencyGuard][WARN] 读取幂等记录列表失败: {}", err);
            return Vec::new();
        }
    };
    let mut matched: Vec<StoredIdempotencyRecord> = records
        .into_iter()
        .filter_map(|ev| {
            let record: IdempotencyRecord = serde_json::from_value(ev.payload).ok()?;
            Some(StoredIdempotencyRecord {
                event_id: ev.event_id,
                occurred_at: ev.occurred_at,
                record,
            })
        })
        .collect();
    matched.reverse();
    if limit > 0 && matched.len() > limit {
        matched.truncate(limit);
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hooks::telemetry_sink::load_recent_hook_telemetry_events;

    #[test]
    fn canonical_fingerprint_is_key_order_invariant_and_honors_explicit_key() {
        let a = json!({ "b": 2, "a": { "y": true, "x": [1, 2] } });
        let b = json!({ "a": { "x": [1, 2], "y": true }, "b": 2 });
        let (fp_a, src_a) = compute_fingerprint("ops", "create_issue", &a, "agent-1", None);
        let (fp_b, src_b) = compute_fingerprint("OPS", "Create_Issue", &b, "agent-1", None);
        assert_eq!(fp_a, fp_b);
        assert_eq!(src_a, "canonical_args");
        assert_eq!(src_b, "canonical_args");

        let (fp_other_scope, _) = compute_fingerprint("ops", "create_issue", &a, "agent-2", None);
        assert_ne!(fp_a, fp_other_scope);

        let k1 = extract_explicit_idempotency_key(&json!({"idempotency_key": " req-42 "}), None);
        let k2 = extract_explicit_idempotency_key(&json!({"idempotency_key": "ignored"}), Some("req-42"));
        assert_eq!(k1.as_deref(), Some("req-42"));
        assert_eq!(k2.as_deref(), Some("req-42"));

        let (fp_k1, src_k1) = compute_fingerprint("ops", "create_issue", &json!({"x": 1}), "agent-1", k1.as_deref());
        let (fp_k2, src_k2) = compute_fingerprint("ops", "create_issue", &json!({"x": 999}), "agent-1", k2.as_deref());
        assert_eq!(fp_k1, fp_k2);
        assert_eq!(src_k1, "explicit_key");
        assert_eq!(src_k2, "explicit_key");
        assert_ne!(fp_k1, fp_a);
    }

    #[test]
    fn readonly_and_dry_run_tools_are_exempt() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let empty = json!({});
        for name in [
            "get_user",
            "list_files",
            "read_file",
            "search_docs",
            "query_sql",
            "describe_table",
            "inspect_pod",
            "check_health",
            "fetch_item",
            "stat_path",
            "find_symbol",
            "verify_sig",
            "audit_log",
            "brief",
            "ping",
            "echo",
            "ops__read_config",
            "ops__get-status",
        ] {
            assert!(!is_mutating_tool(name, &empty), "{name} should be exempt");
        }
        assert!(is_mutating_tool("file_delete", &empty));
        assert!(is_mutating_tool("create_issue", &empty));
        assert!(is_mutating_tool("ops__post_comment", &empty));
        assert!(!is_mutating_tool("file_delete", &json!({"dry_run": true})));
        assert!(!is_mutating_tool("file_delete", &json!({"dryRun": true})));

        let dry_args = json!({"dry_run": true});
        let input = IdempotencyCheckInput::new("ops", "file_delete", &dry_args, "agent-1");
        assert!(matches!(
            check_or_block_at(&storage, &input, 1_700_000_000),
            IdempotencyDecision::Exempt { .. }
        ));
        assert!(record_execution_outcome_at(&storage, &input, true, 1_700_000_000)
            .expect("record dry_run")
            .is_none());
        assert!(list_recent_records(&storage, 10).is_empty());
    }

    #[test]
    fn failed_call_does_not_lock_and_succeeded_call_blocks_until_ttl_expires() {
        let storage = Storage::open_in_memory().expect("open_in_memory");
        let args = json!({"path": "/tmp/target.txt", "secret_token": "SUPER-SECRET-VALUE-999"});
        let input = IdempotencyCheckInput::new("ops", "file_delete", &args, "agent-1")
            .with_ttl_secs(60);
        let t0 = 1_700_000_000;

        // 1. First call allowed
        assert!(matches!(
            check_or_block_at(&storage, &input, t0),
            IdempotencyDecision::Allow { mutating: true, .. }
        ));

        // 2. Failed call does NOT commit dedup lock -> retry remains allowed
        assert!(record_execution_outcome_at(&storage, &input, false, t0)
            .expect("record failed")
            .is_none());
        assert!(matches!(
            check_or_block_at(&storage, &input, t0 + 10),
            IdempotencyDecision::Allow { mutating: true, .. }
        ));

        // 3. Succeeded call commits dedup lock -> duplicate blocked within TTL
        let committed = record_execution_outcome_at(&storage, &input, true, t0 + 10)
            .expect("record success")
            .expect("should return record");
        assert!(committed.succeeded);
        assert_eq!(committed.expires_at_epoch, t0 + 70);

        let blocked = check_or_block_at(&storage, &input, t0 + 30);
        match blocked {
            IdempotencyDecision::Block {
                code,
                retry_after_secs,
                ..
            } => {
                assert_eq!(code, IDEMPOTENCY_BLOCK_CODE);
                assert_eq!(retry_after_secs, 40);
            }
            other => panic!("expected Block, got {other:?}"),
        }

        // 4. Different arguments are NOT blocked
        let other_args = json!({"path": "/tmp/other.txt"});
        let other_input = IdempotencyCheckInput::new("ops", "file_delete", &other_args, "agent-1")
            .with_ttl_secs(60);
        assert!(matches!(
            check_or_block_at(&storage, &other_input, t0 + 30),
            IdempotencyDecision::Allow { mutating: true, .. }
        ));

        // 5. After TTL expires, retry is allowed again
        assert!(matches!(
            check_or_block_at(&storage, &input, t0 + 70),
            IdempotencyDecision::Allow { mutating: true, .. }
        ));

        // 6. Verify no raw secrets or raw args leaked into kernel_event_log
        let events = storage
            .provider()
            .event_query(&EventQueryFilter {
                stream: Some(IDEMPOTENCY_STREAM.to_string()),
                ..Default::default()
            })
            .expect("query idempotency stream");
        assert_eq!(events.len(), 2); // 1 committed + 1 blocked
        let serialized = serde_json::to_string(&events).expect("serialize events");
        assert!(!serialized.contains("SUPER-SECRET-VALUE-999"));
        assert!(!serialized.contains("/tmp/target.txt"));

        // 7. list_recent_records returns latest first
        let recent = list_recent_records(&storage, 10);
        assert_eq!(recent.len(), 2);
        assert_eq!(recent[0].record.outcome, "blocked");
        assert_eq!(recent[1].record.outcome, "committed");

        // 8. Zero-token telemetry emitted with exact action_kind/outcome contract
        let telemetry = load_recent_hook_telemetry_events(&storage, Some(TELEMETRY_KIND_IDEMPOTENCY), None, 20);
        assert_eq!(telemetry.len(), 3); // release_retryable, commit_lock, duplicate_block
        assert_eq!(telemetry[0].event.action_kind, "release_retryable");
        assert_eq!(telemetry[0].event.outcome, "failed_retryable");
        assert_eq!(telemetry[1].event.action_kind, "commit_lock");
        assert_eq!(telemetry[1].event.outcome, "committed");
        assert_eq!(telemetry[2].event.action_kind, "duplicate_block");
        assert_eq!(telemetry[2].event.outcome, "blocked");
        assert!(telemetry.iter().all(|t| t.event.raw_bytes == 0 && t.event.out_bytes == 0));
    }
}
