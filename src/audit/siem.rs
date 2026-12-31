use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{bail, Result};
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use agent_body_sdk::{ActionEnvelope, AuditEnvelope, CallerIdentity, EventQueryFilter, KernelEventRecord};

use crate::storage::canonical::{CanonicalAuditPayload, CANONICAL_AUDIT_SOURCE};
use crate::storage::models::AuditEventRecord;
use crate::storage::StorageProvider;

const SIEM_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiemOutboxPayload {
    pub schema_version: u32,
    pub audit_record: AuditEventRecord,
    pub envelope: AuditEnvelope,
    pub action_envelope: Option<ActionEnvelope>,
}

fn build_payload(rec: &AuditEventRecord, action: Option<&ActionEnvelope>) -> SiemOutboxPayload {
    let caller = action
        .map(|action| action.caller.clone())
        .unwrap_or_else(|| CallerIdentity {
            caller_id: rec.actor_id.clone(),
            auth_method: rec.source_channel.clone(),
            ..CallerIdentity::default()
        });
    SiemOutboxPayload {
        schema_version: SIEM_SCHEMA_VERSION,
        audit_record: rec.clone(),
        envelope: AuditEnvelope {
            trace_id: rec.trace_id.clone(),
            caller,
            domain: rec.domain.clone(),
            operation: format!("{}:{}", rec.category, rec.action),
            target: rec.target_id.clone(),
            outcome: rec.outcome.clone(),
            before_after_delta: Some(rec.before_after_delta.clone()),
            evidence_sha256: rec.evidence_sha256.clone(),
            recorded_at: rec.created_at.clone(),
            action: action.cloned(),
        },
        action_envelope: action.cloned(),
    }
}

fn build_event(payload: SiemOutboxPayload) -> Result<KernelEventRecord> {
    Ok(KernelEventRecord {
        schema_version: agent_body_sdk::KERNEL_EVENT_SCHEMA_VERSION,
        event_id: format!("siem:{}", payload.audit_record.event_id),
        stream: "siem_outbox".to_string(),
        event_type: "siem.audit.export".to_string(),
        source_ext: CANONICAL_AUDIT_SOURCE.to_string(),
        entity_id: Some(payload.audit_record.event_id.clone()),
        occurred_at: payload.audit_record.created_at.clone(),
        payload: serde_json::to_value(&payload)?,
        evidence_sha256: payload.audit_record.evidence_sha256.clone(),
        action: payload.action_envelope.clone(),
    })
}

pub fn append_best_effort(
    provider: &dyn StorageProvider,
    rec: &AuditEventRecord,
    action: Option<&ActionEnvelope>,
) {
    let payload = build_payload(rec, action);
    let event = match build_event(payload) {
        Ok(event) => event,
        Err(e) => {
            eprintln!("[AuditSIEM] 构造投影事件失败(已降级忽略): {}", e);
            return;
        }
    };
    if let Err(e) = provider.event_append("siem_outbox", &event) {
        eprintln!("[AuditSIEM] 写入 outbox 失败(已降级忽略): {}", e);
    }
}

pub fn rebuild(
    provider: &dyn StorageProvider,
    audits: &[CanonicalAuditPayload],
) -> Result<usize> {
    let events = audits
        .iter()
        .map(|payload| {
            build_payload(&payload.audit_record, payload.action_envelope.as_ref())
        })
        .map(build_event)
        .collect::<Result<Vec<_>>>()?;
    provider.event_replace_stream("siem_outbox", CANONICAL_AUDIT_SOURCE, &events)
}

fn load(provider: &dyn StorageProvider) -> Result<Vec<SiemOutboxPayload>> {
    let events = provider.event_query(&EventQueryFilter {
        stream: Some("siem_outbox".to_string()),
        source_ext: Some(CANONICAL_AUDIT_SOURCE.to_string()),
        limit: 0,
        ..Default::default()
    })?;
    let mut out = Vec::with_capacity(events.len());
    for event in events {
        event.validate().map_err(anyhow::Error::msg)?;
        let payload: SiemOutboxPayload = serde_json::from_value(event.payload)
            .map_err(|e| anyhow::anyhow!("解析旗舰 SIEM outbox 载荷失败: {}", e))?;
        if payload.schema_version != SIEM_SCHEMA_VERSION {
            bail!("不支持的旗舰 SIEM outbox 载荷版本: {}", payload.schema_version);
        }
        out.push(payload);
    }
    Ok(out)
}

fn serialized(payload: &SiemOutboxPayload) -> Result<String> {
    Ok(serde_json::to_string(payload)?)
}

pub fn check(
    provider: &dyn StorageProvider,
    expected: &[CanonicalAuditPayload],
) -> Result<(usize, Option<String>)> {
    let actual = load(provider)?;
    let expected_map = expected
        .iter()
        .map(|payload| {
            let projected = build_payload(
                &payload.audit_record,
                payload.action_envelope.as_ref(),
            );
            Ok((projected.audit_record.event_id.clone(), serialized(&projected)?))
        })
        .collect::<Result<BTreeMap<_, _>>>()?;
    let actual_map = actual
        .iter()
        .map(|payload| Ok((payload.audit_record.event_id.clone(), serialized(payload)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    if expected_map.len() != actual_map.len() {
        return Ok((
            actual.len(),
            Some(format!(
                "SIEM 事件数量不一致: expected={}, actual={}",
                expected_map.len(),
                actual_map.len()
            )),
        ));
    }
    for (event_id, expected_value) in expected_map {
        match actual_map.get(&event_id) {
            None => return Ok((actual.len(), Some(format!("SIEM 缺少事件: {}", event_id)))),
            Some(actual_value) if actual_value != &expected_value => {
                return Ok((
                    actual.len(),
                    Some(format!("SIEM 事件内容不一致: {}", event_id)),
                ))
            }
            _ => {}
        }
    }
    Ok((actual.len(), None))
}

fn otlp_attr(key: &str, value: &str) -> Value {
    json!({
        "key": key,
        "value": { "stringValue": value }
    })
}

fn rfc3339_to_unix_nanos(ts: &str) -> String {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .and_then(|dt| dt.timestamp_nanos_opt())
        .map(|ns| ns.max(0).to_string())
        .unwrap_or_else(|| "0".to_string())
}

fn outcome_to_severity(outcome: &str) -> &'static str {
    let lower = outcome.to_ascii_lowercase();
    if lower.contains("fail")
        || lower.contains("error")
        || lower.contains("deny")
        || lower.contains("denied")
        || lower.contains("block")
    {
        "ERROR"
    } else if lower.contains("warn") || lower.contains("partial") || lower.contains("retry") {
        "WARN"
    } else {
        "INFO"
    }
}

/// 将 `siem_outbox` 流中的规范审计记录导出为 JSONL 或 OpenTelemetry Logs JSON。
pub fn export_outbox_records(
    provider: &dyn StorageProvider,
    format: &str,
    limit: usize,
) -> Result<String> {
    let normalized = format.trim().to_ascii_lowercase();
    let mut records = load(provider)?;
    if limit > 0 && records.len() > limit {
        records.truncate(limit);
    }
    match normalized.as_str() {
        "jsonl" => {
            let mut lines = Vec::with_capacity(records.len());
            for payload in &records {
                lines.push(serialized(payload)?);
            }
            Ok(lines.join("\n"))
        }
        "otlp_json" | "otlp-json" => {
            let mut log_records = Vec::with_capacity(records.len());
            for payload in &records {
                let rec = &payload.audit_record;
                let body_json = serialized(payload)?;
                log_records.push(json!({
                    "timeUnixNano": rfc3339_to_unix_nanos(&rec.created_at),
                    "severityText": outcome_to_severity(&rec.outcome),
                    "body": { "stringValue": body_json },
                    "traceId": rec.trace_id,
                    "attributes": [
                        otlp_attr("event.id", &rec.event_id),
                        otlp_attr("agent_body.domain", &rec.domain),
                        otlp_attr("agent_body.category", &rec.category),
                        otlp_attr("agent_body.action", &rec.action),
                        otlp_attr("agent_body.outcome", &rec.outcome),
                        otlp_attr("agent_body.actor_id", &rec.actor_id),
                        otlp_attr("agent_body.target_id", &rec.target_id),
                        otlp_attr("agent_body.evidence_sha256", &rec.evidence_sha256)
                    ]
                }));
            }
            let otlp_payload = json!({
                "resourceLogs": [{
                    "resource": {
                        "attributes": [
                            otlp_attr("service.name", "agent-body")
                        ]
                    },
                    "scopeLogs": [{
                        "scope": { "name": "agent-body.audit.siem" },
                        "logRecords": log_records
                    }]
                }]
            });
            Ok(serde_json::to_string(&otlp_payload)?)
        }
        _ => bail!(
            "不支持的 SIEM 导出格式: {}（可选: jsonl, otlp-json）",
            format
        ),
    }
}

/// 严格校验 SIEM webhook URL，防止控制字符/CRLF 注入与非法主机/端口。
pub fn validate_webhook_url(url: &str) -> Result<()> {
    if url.is_empty() {
        bail!("SIEM webhook URL 不能为空");
    }
    if url.bytes().any(|b| b < 0x20 || b == 0x7f) {
        bail!("SIEM webhook URL 包含非法控制字符或 CRLF");
    }
    let rest = if let Some(stripped) = url.strip_prefix("http://") {
        stripped
    } else if let Some(stripped) = url.strip_prefix("https://") {
        stripped
    } else {
        bail!("SIEM webhook URL 仅支持 http:// 或 https:// 协议: {}", url);
    };
    let authority_end = rest
        .find(['/', '?', '#'])
        .unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        bail!("SIEM webhook URL 缺少主机名: {}", url);
    }
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    if host_port.is_empty() {
        bail!("SIEM webhook URL 主机名无效: {}", url);
    }
    let (host, port_opt) = if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6_host, tail)) = after_open.split_once(']') else {
            bail!("SIEM webhook URL IPv6 主机名未闭合: {}", url);
        };
        if let Some(port_str) = tail.strip_prefix(':') {
            (ipv6_host, Some(port_str))
        } else if tail.is_empty() {
            (ipv6_host, None)
        } else {
            bail!("SIEM webhook URL IPv6 端口语法无效: {}", url);
        }
    } else if let Some((h, p)) = host_port.rsplit_once(':') {
        (h, Some(p))
    } else {
        (host_port, None)
    };
    if host.trim().is_empty() {
        bail!("SIEM webhook URL 主机名不能为空: {}", url);
    }
    if let Some(port_str) = port_opt {
        let port: u16 = port_str
            .parse()
            .map_err(|_| anyhow::anyhow!("SIEM webhook URL 端口无效: {}", port_str))?;
        if port == 0 {
            bail!("SIEM webhook URL 端口不能为 0");
        }
    }
    Ok(())
}

/// 将导出的 SIEM 载荷通过 HTTP/HTTPS POST 推送至目标 webhook。
pub fn push_webhook(
    url: &str,
    content_type: &str,
    body: &str,
    timeout_secs: u64,
) -> Result<u16> {
    validate_webhook_url(url)?;
    if content_type.is_empty() || content_type.bytes().any(|b| b < 0x20 || b == 0x7f) {
        bail!("SIEM webhook Content-Type 非法");
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs.max(1)))
        .build()
        .map_err(|e| anyhow::anyhow!("初始化 SIEM HTTP 客户端失败: {}", e))?;
    let resp = client
        .post(url)
        .header("Content-Type", content_type)
        .body(body.to_owned())
        .send()
        .map_err(|e| anyhow::anyhow!("推送 SIEM webhook 失败 ({}): {}", url, e))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) {
        let snippet = resp
            .text()
            .map(|t| t.chars().take(200).collect::<String>())
            .unwrap_or_default();
        bail!(
            "SIEM webhook 返回非 2xx 状态码: HTTP {} ({})",
            status,
            snippet
        );
    }
    Ok(status)
}
