//! FDE 岗位包 M3：盲区飞轮 (`gaps`)、去敏结晶导出 (`export --sanitize`) 与零 Token 遥测。
//!
//! 严守零新增表与零顶层膨胀原则：
//! - 盲区信号复用 `kernel_event_log(stream="fde_gap_signal")`；
//! - 零 Token 遥测复用 `hook_telemetry(kind="fde_role_pack")`（供 `FEATURE_CATALOG` #23 评估）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use agent_body_sdk::{EventQueryFilter, KernelEventRecord, KERNEL_EVENT_SCHEMA_VERSION};
use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::benchmark::provenance::sha256_hex;
use crate::ecosystem::role_pack::{has_secret_leak, RolePackBundle};
use crate::ecosystem::role_pack_studio::get_role_graph_projection;
use crate::hooks::prescription::truncate_utf8_bytes;
use crate::hooks::telemetry_sink::{
    record_hook_telemetry_with_storage_best_effort, HookTelemetryEvent,
};
use crate::scanner::SecretRedactor;
use crate::storage::canonical::CANONICAL_AUDIT_SOURCE;
use crate::storage::Storage;

pub const FDE_GAP_SIGNAL_STREAM: &str = "fde_gap_signal";
pub const TELEMETRY_KIND_FDE_ROLE_PACK: &str = "fde_role_pack";
const MAX_TELEMETRY_DETAIL_BYTES: usize = 240;
const MAX_GAP_TEXT_BYTES: usize = 360;

// ── Public Types ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GapBucket {
    pub key: String,
    pub count: usize,
    pub last_seen_at: String,
    #[serde(default)]
    pub sample_detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingSupersedesGap {
    pub source_id: String,
    pub target_id: String,
    pub evidence_tier: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleGapsReport {
    pub role_id: String,
    #[serde(default)]
    pub since: Option<String>,
    pub total_signals: usize,
    pub zero_hit_count: usize,
    pub guard_blocked_count: usize,
    pub handoff_escalated_count: usize,
    pub top_zero_hit_queries: Vec<GapBucket>,
    pub top_guard_blocks: Vec<GapBucket>,
    pub top_handoff_escalations: Vec<GapBucket>,
    pub pending_supersedes: Vec<PendingSupersedesGap>,
    pub recommendations: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RoleExportOptions {
    pub sanitize: bool,
    pub force: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleExportReport {
    pub role_id: String,
    pub source_dir: String,
    pub out_dir: String,
    pub exported_files: Vec<String>,
    pub redacted_table_names: usize,
    pub placeholder_corpus_files: usize,
    pub audit_findings: Vec<String>,
    pub sanitized_ok: bool,
}

// ── Zero-Token Telemetry & Gap Signals ────────────────────────────────────────

pub fn emit_fde_role_telemetry(
    storage: &Storage,
    action_kind: &str,
    outcome: &str,
    role_id: &str,
    detail: &str,
) {
    let ev = HookTelemetryEvent {
        kind: TELEMETRY_KIND_FDE_ROLE_PACK.to_string(),
        brain_client: "agent-body".to_string(),
        tool_name: format!("role:{role_id}"),
        action_kind: action_kind.to_string(),
        raw_bytes: 0,
        out_bytes: 0,
        saved_bytes: 0,
        est_tokens_saved: 0,
        exit_code: None,
        outcome: outcome.to_string(),
        detail: truncate_utf8_bytes(detail.trim(), MAX_TELEMETRY_DETAIL_BYTES),
    };
    record_hook_telemetry_with_storage_best_effort(storage, &ev);
}

pub fn record_fde_gap_signal(
    storage: &Storage,
    role_id: &str,
    kind: &str,
    query_or_target: &str,
    detail: &str,
    meta: Value,
) -> Result<String> {
    let event_type = match kind {
        "zero_hit" | "guard_blocked" | "supersedes_conflict" | "handoff_escalated" => kind,
        other => bail!("不支持的 fde_gap_signal 类型: {other}"),
    };
    let clean_target = truncate_utf8_bytes(
        SecretRedactor::redact_preserving_newlines(query_or_target.trim()).trim(),
        MAX_GAP_TEXT_BYTES,
    );
    let clean_detail = truncate_utf8_bytes(
        SecretRedactor::redact_preserving_newlines(detail.trim()).trim(),
        MAX_GAP_TEXT_BYTES,
    );
    let now = Utc::now().to_rfc3339();
    let event_id = format!("fde-gap-{}", Uuid::new_v4());
    let payload = json!({
        "role_id": role_id,
        "kind": event_type,
        "target": clean_target,
        "detail": clean_detail,
        "meta": meta,
    });
    let payload_str = payload.to_string();
    let checksum = sha256_hex(&format!("{event_id}|{event_type}|{payload_str}"));
    let rec = KernelEventRecord {
        schema_version: KERNEL_EVENT_SCHEMA_VERSION,
        event_id: event_id.clone(),
        stream: FDE_GAP_SIGNAL_STREAM.to_string(),
        event_type: event_type.to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(role_id.to_string()),
        occurred_at: now,
        payload,
        evidence_sha256: checksum,
        action: None,
    };
    storage
        .provider()
        .event_append(FDE_GAP_SIGNAL_STREAM, &rec)
        .context("写入 fde_gap_signal 失败")?;
    Ok(event_id)
}

// ── Gap Flywheel Aggregation ──────────────────────────────────────────────────

pub fn aggregate_role_gaps(
    storage: &Storage,
    role_id: &str,
    since: Option<&str>,
    limit: usize,
) -> Result<RoleGapsReport> {
    let since_dt = match since.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => Some(
            DateTime::parse_from_rfc3339(raw)
                .map(|d| d.with_timezone(&Utc))
                .with_context(|| format!("--since 不是合法 RFC3339 时间戳: {raw}"))?,
        ),
        None => None,
    };
    let cap = limit.clamp(1, 100);
    let events = storage
        .provider()
        .event_query(&EventQueryFilter {
            stream: Some(FDE_GAP_SIGNAL_STREAM.to_string()),
            event_type: None,
            source_ext: None,
            action_id: None,
            since_iso: since.map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
            until_iso: None,
            limit: 5000,
        })
        .context("读取 fde_gap_signal 失败")?;

    let mut zero_hit_map: BTreeMap<String, GapBucket> = BTreeMap::new();
    let mut blocked_map: BTreeMap<String, GapBucket> = BTreeMap::new();
    let mut handoff_map: BTreeMap<String, GapBucket> = BTreeMap::new();
    let mut total_signals = 0usize;
    let mut zero_hit_count = 0usize;
    let mut guard_blocked_count = 0usize;
    let mut handoff_escalated_count = 0usize;

    for ev in events {
        if let Some(min_dt) = since_dt {
            if let Ok(ev_dt) = DateTime::parse_from_rfc3339(&ev.occurred_at) {
                if ev_dt.with_timezone(&Utc) < min_dt {
                    continue;
                }
            }
        }
        let payload = &ev.payload;
        let ev_role = payload
            .get("role_id")
            .and_then(Value::as_str)
            .unwrap_or(ev.entity_id.as_deref().unwrap_or(""));
        if ev_role != role_id {
            continue;
        }
        let kind = payload
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or(ev.event_type.as_str());
        let target = payload
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("(empty)")
            .to_string();
        let detail = payload
            .get("detail")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        total_signals += 1;

        let bucket_map = match kind {
            "zero_hit" => {
                zero_hit_count += 1;
                &mut zero_hit_map
            }
            "guard_blocked" => {
                guard_blocked_count += 1;
                &mut blocked_map
            }
            "handoff_escalated" => {
                handoff_escalated_count += 1;
                &mut handoff_map
            }
            _ => continue,
        };
        let entry = bucket_map.entry(target.clone()).or_insert_with(|| GapBucket {
            key: target,
            count: 0,
            last_seen_at: ev.occurred_at.clone(),
            sample_detail: detail.clone(),
        });
        entry.count += 1;
        if ev.occurred_at >= entry.last_seen_at {
            entry.last_seen_at = ev.occurred_at;
            if !detail.is_empty() {
                entry.sample_detail = detail;
            }
        }
    }

    let pending_supersedes = match get_role_graph_projection(storage, role_id) {
        Ok(proj) => proj
            .supersedes_edges
            .into_iter()
            .filter(|e| e.status == "pending_review")
            .map(|e| PendingSupersedesGap {
                source_id: e.source_id,
                target_id: e.target_id,
                evidence_tier: e.evidence_tier,
            })
            .collect(),
        Err(_) => Vec::new(),
    };

    let top_zero_hit_queries = sort_top_buckets(zero_hit_map, cap);
    let top_guard_blocks = sort_top_buckets(blocked_map, cap);
    let top_handoff_escalations = sort_top_buckets(handoff_map, cap);

    let mut recommendations = Vec::new();
    if let Some(first) = top_zero_hit_queries.first() {
        recommendations.push(format!(
            "优先补齐 '{}' 相关手册/SOP（0 命中 {} 次）",
            first.key, first.count
        ));
    }
    if let Some(first) = top_guard_blocks.first() {
        recommendations.push(format!(
            "核查高频拦截点 '{}'（触发 {} 次），完善操作前检查或替代只读流程",
            first.key, first.count
        ));
    }
    if !pending_supersedes.is_empty() {
        recommendations.push(format!(
            "存在 {} 条待确认 supersedes 冲突边，请在 Onboarding Studio 审核确认",
            pending_supersedes.len()
        ));
    }
    if let Some(first) = top_handoff_escalations.first() {
        recommendations.push(format!(
            "沉淀高频人工接管场景 '{}'（{} 次）为标准 SOP 与考题",
            first.key, first.count
        ));
    }

    Ok(RoleGapsReport {
        role_id: role_id.to_string(),
        since: since.map(|s| s.to_string()),
        total_signals,
        zero_hit_count,
        guard_blocked_count,
        handoff_escalated_count,
        top_zero_hit_queries,
        top_guard_blocks,
        top_handoff_escalations,
        pending_supersedes,
        recommendations,
    })
}

fn sort_top_buckets(map: BTreeMap<String, GapBucket>, limit: usize) -> Vec<GapBucket> {
    let mut items: Vec<GapBucket> = map.into_values().collect();
    items.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| b.last_seen_at.cmp(&a.last_seen_at))
    });
    items.truncate(limit);
    items
}

// ── Sanitized Role Pack Export ────────────────────────────────────────────────

fn is_overlapping_dir(a: &Path, b: &Path) -> bool {
    let ca = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca == cb || cb.starts_with(&ca) || ca.starts_with(&cb)
}

fn extract_ddl_table_names(bundle: &RolePackBundle) -> Vec<String> {
    let mut tables = BTreeSet::new();
    let Ok(re) = Regex::new(
        r"(?im)\bCREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?(?:[a-zA-Z0-9_]+\.)?([a-zA-Z_][a-zA-Z0-9_]*)",
    ) else {
        return Vec::new();
    };
    for src in &bundle.corpus.sources {
        if src.slot != "data_schema" {
            continue;
        }
        let path = bundle.pack_dir.join(&src.path);
        if let Ok(raw) = fs::read_to_string(&path) {
            for cap in re.captures_iter(&raw) {
                if let Some(m) = cap.get(1) {
                    let name = m.as_str().to_string();
                    if name.len() >= 5 {
                        tables.insert(name);
                    }
                }
            }
        }
    }
    tables.into_iter().collect()
}

fn sanitize_text_with_literals(input: &str, literals: &[String]) -> String {
    let mut out = SecretRedactor::redact_preserving_newlines(input);
    if let Ok(re_ip) = Regex::new(
        r"\b(?:10\.\d{1,3}\.\d{1,3}\.\d{1,3}|127\.\d{1,3}\.\d{1,3}\.\d{1,3}|192\.168\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3})\b",
    ) {
        out = re_ip.replace_all(&out, "<PRIVATE_IP>").into_owned();
    }
    if let Ok(re_email) = Regex::new(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b") {
        out = re_email.replace_all(&out, "<CONTACT_EMAIL>").into_owned();
    }
    if let Ok(re_domain) =
        Regex::new(r"(?i)\b(?:[a-z0-9-]+\.)+(?:internal|corp|local|lan|example\.com)\b")
    {
        out = re_domain.replace_all(&out, "<INTERNAL_HOST>").into_owned();
    }
    for lit in literals {
        if lit.len() >= 5 && !lit.starts_with('<') {
            out = out.replace(lit, "<PRIMARY_ENTITY>");
        }
    }
    out
}

pub fn export_sanitized_role_pack(
    role_dir: &Path,
    out_dir: &Path,
    opts: &RoleExportOptions,
) -> Result<RoleExportReport> {
    if !opts.sanitize {
        bail!("导出阻断: 必须显式指定 --sanitize 才会执行跨客户去敏结晶导出");
    }
    if is_overlapping_dir(role_dir, out_dir) {
        bail!("导出阻断: --out 目录不得与源岗位包目录相同或存在父子嵌套");
    }
    if out_dir.exists() {
        let mut entries = fs::read_dir(out_dir)?;
        if entries.next().is_some() && !opts.force {
            bail!("导出阻断: 目标目录非空（如需覆盖请传入 --force）: {}", out_dir.display());
        }
    }
    fs::create_dir_all(out_dir)
        .with_context(|| format!("创建导出目录失败: {}", out_dir.display()))?;

    let bundle = RolePackBundle::load_from_dir(role_dir)?;
    let table_names = extract_ddl_table_names(&bundle);

    let mut forbidden_literals = Vec::new();
    for meta in [
        bundle.role.role.org_unit.as_str(),
        bundle.role.role.owner.as_str(),
        bundle.role.role.tenant_id.as_str(),
        bundle.role.role.escalation_channel.as_deref().unwrap_or(""),
    ] {
        let t = meta.trim();
        if t.len() >= 4 && !t.starts_with('<') && t != "default" {
            forbidden_literals.push(t.to_string());
        }
    }
    forbidden_literals.extend(table_names.iter().cloned());

    let mut exported_files = Vec::new();

    // 1. role.toml
    let mut role_cfg = bundle.role.clone();
    role_cfg.role.org_unit = "<ORG_UNIT>".to_string();
    role_cfg.role.owner = "<ROLE_OWNER>".to_string();
    role_cfg.role.tenant_id = "<TENANT_SCOPE>".to_string();
    role_cfg.role.escalation_channel = Some("<ESCALATION_CHANNEL>".to_string());
    role_cfg.role.summary = sanitize_text_with_literals(&role_cfg.role.summary, &forbidden_literals);
    role_cfg.role.responsibilities = role_cfg
        .role
        .responsibilities
        .iter()
        .map(|s| sanitize_text_with_literals(s, &forbidden_literals))
        .collect();
    role_cfg.role.forbidden_actions = role_cfg
        .role
        .forbidden_actions
        .iter()
        .map(|s| sanitize_text_with_literals(s, &forbidden_literals))
        .collect();
    if let Some(brief) = &mut role_cfg.brief {
        brief.pinned_facts = brief
            .pinned_facts
            .iter()
            .map(|s| sanitize_text_with_literals(s, &forbidden_literals))
            .collect();
    }
    fs::write(out_dir.join("role.toml"), toml::to_string_pretty(&role_cfg)?)?;
    exported_files.push("role.toml".to_string());

    // 2. corpus.toml + placeholder skeleton files (zero raw customer corpus)
    let corpus_cfg = bundle.corpus.clone();
    let mut placeholder_corpus_files = 0usize;
    for src in &corpus_cfg.sources {
        let dst = out_dir.join(&src.path);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let placeholder = match src.chunking.as_deref().unwrap_or("") {
            "sql_ddl" => format!(
                "-- [SANITIZED PLACEHOLDER] slot={} source_id={}\n-- Replace with customer DDL schema.\n",
                src.slot, src.id
            ),
            "openapi" => format!(
                "# [SANITIZED PLACEHOLDER] slot={} source_id={}\nopenapi: 3.0.3\ninfo:\n  title: <API_TITLE>\n  version: 0.0.0\npaths: {{}}\n",
                src.slot, src.id
            ),
            _ => format!(
                "# [SANITIZED PLACEHOLDER] slot={} source_id={}\n\nReplace with sanitized role documentation template.\n",
                src.slot, src.id
            ),
        };
        fs::write(&dst, placeholder)?;
        exported_files.push(src.path.replace('\\', "/"));
        placeholder_corpus_files += 1;
    }
    fs::write(
        out_dir.join("corpus.toml"),
        toml::to_string_pretty(&corpus_cfg)?,
    )?;
    exported_files.push("corpus.toml".to_string());

    // 3. connectors.toml (endpoints stripped to placeholders)
    let mut conn_cfg = bundle.connectors.clone();
    for m in &mut conn_cfg.mcp {
        m.command = "<MCP_SERVER_CMD>".to_string();
        if !m.endpoint.is_empty() {
            m.endpoint = "https://<MCP_HOST>".to_string();
        }
        m.usage_example = m
            .usage_example
            .as_deref()
            .map(|s| sanitize_text_with_literals(s, &forbidden_literals));
    }
    for a in &mut conn_cfg.api {
        a.endpoint = "https://<API_HOST>".to_string();
        a.usage_example = a
            .usage_example
            .as_deref()
            .map(|s| sanitize_text_with_literals(s, &forbidden_literals));
    }
    for d in &mut conn_cfg.databases {
        let eng = if d.engine.is_empty() {
            "postgresql"
        } else {
            d.engine.as_str()
        };
        d.endpoint = format!("{eng}://<CORE_DB_HOST>:5432/<DB_NAME>");
        d.usage_example = d
            .usage_example
            .as_deref()
            .map(|s| sanitize_text_with_literals(s, &forbidden_literals));
    }
    fs::write(
        out_dir.join("connectors.toml"),
        toml::to_string_pretty(&conn_cfg)?,
    )?;
    exported_files.push("connectors.toml".to_string());

    // 4. guards.toml (keep guard patterns, scrub tenant metadata & entity names)
    let mut guards_cfg = bundle.guards.clone();
    guards_cfg.pack.author = "<ROLE_OWNER>".to_string();
    guards_cfg.pack.description =
        sanitize_text_with_literals(&guards_cfg.pack.description, &forbidden_literals);
    for g in &mut guards_cfg.domain_guards {
        g.reason = sanitize_text_with_literals(&g.reason, &forbidden_literals);
        g.prescription = sanitize_text_with_literals(&g.prescription, &forbidden_literals);
    }
    fs::write(
        out_dir.join("guards.toml"),
        toml::to_string_pretty(&guards_cfg)?,
    )?;
    exported_files.push("guards.toml".to_string());

    // 5. exam.toml (keep thresholds and skeleton structure, scrub entity strings)
    let mut exam_cfg = bundle.exam.clone();
    for c in &mut exam_cfg.cases {
        c.description = sanitize_text_with_literals(&c.description, &forbidden_literals);
        if let Some(q) = &mut c.query {
            *q = sanitize_text_with_literals(q, &forbidden_literals);
        }
        c.must_include_terms = c
            .must_include_terms
            .iter()
            .map(|t| sanitize_text_with_literals(t, &forbidden_literals))
            .collect();
    }
    fs::write(
        out_dir.join("exam.toml"),
        toml::to_string_pretty(&exam_cfg)?,
    )?;
    exported_files.push("exam.toml".to_string());

    // 6. Mandatory post-export leak self-audit (fail-closed)
    let audit_findings = audit_sanitized_export_dir(out_dir, &forbidden_literals)?;
    if !audit_findings.is_empty() {
        bail!(
            "去敏导出自检阻断（检测到 {} 处疑似私密残留）: {}",
            audit_findings.len(),
            audit_findings.join(" | ")
        );
    }

    Ok(RoleExportReport {
        role_id: bundle.role.role.id,
        source_dir: role_dir.display().to_string(),
        out_dir: out_dir.display().to_string(),
        exported_files,
        redacted_table_names: table_names.len(),
        placeholder_corpus_files,
        audit_findings,
        sanitized_ok: true,
    })
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_dir() {
            collect_files_recursive(&p, out)?;
        } else {
            out.push(p);
        }
    }
    Ok(())
}

pub fn audit_sanitized_export_dir(
    out_dir: &Path,
    forbidden_literals: &[String],
) -> Result<Vec<String>> {
    let mut files = Vec::new();
    collect_files_recursive(out_dir, &mut files)?;
    files.sort();

    let re_ip = Regex::new(
        r"\b(?:10\.\d{1,3}\.\d{1,3}\.\d{1,3}|127\.\d{1,3}\.\d{1,3}\.\d{1,3}|192\.168\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01])\.\d{1,3}\.\d{1,3})\b",
    )?;
    let re_domain =
        Regex::new(r"(?i)\b(?:[a-z0-9-]+\.)+(?:internal|corp|local|lan|example\.com)\b")?;
    let re_email = Regex::new(r"(?i)\b[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}\b")?;

    let mut findings = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(out_dir)
            .unwrap_or(&file)
            .to_string_lossy()
            .replace('\\', "/");
        let content = match fs::read_to_string(&file) {
            Ok(s) => s,
            Err(_) => continue,
        };
        if has_secret_leak(&content) {
            findings.push(format!("{rel}: 检测到明文密钥/私钥特征"));
        }
        if let Some(m) = re_ip.find(&content) {
            findings.push(format!("{rel}: 残留私有 IPv4 '{}'", m.as_str()));
        }
        if let Some(m) = re_domain.find(&content) {
            findings.push(format!("{rel}: 残留内网域名 '{}'", m.as_str()));
        }
        if let Some(m) = re_email.find(&content) {
            findings.push(format!("{rel}: 残留邮箱 '{}'", m.as_str()));
        }
        for lit in forbidden_literals {
            let t = lit.trim();
            if t.len() >= 4 && !t.starts_with('<') && content.contains(t) {
                findings.push(format!("{rel}: 残留客户私密字面量 '{t}'"));
            }
        }
    }
    Ok(findings)
}
